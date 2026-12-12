//! Pure road planning. All coordinates are block coordinates, inclusive of the deck.
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

pub type Point = [i32; 2];
type Edge = (Point, Point);

// Overworld village random-spread sectors. The generator determines whether
// a start exists, including its biome, spacing exclusions and world settings.
const SECTOR: i32 = 34 * 16;
const REACH: i32 = 2;
const MAX_LENGTH: i64 = 2048;
const STEP: i32 = 8;
const LANES: usize = 5;
const MIDDLE: usize = LANES / 2;
const PAD: i32 = STEP * MIDDLE as i32 + 3;
const MAX_BRIDGE: usize = 100;
const APPROACH: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub ground: i32,
    pub water: Option<i32>,
    pub sand: bool,
}

impl Sample {
    fn deck(self) -> i32 {
        self.water.map_or(self.ground, |y| y + 2)
    }
}

/// A worker-local reader. Queries neither load nor decorate chunks.
pub trait Survey {
    fn village(&mut self, point: Point) -> bool;
    fn sample(&mut self, p: Point) -> Option<Sample>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub pos: Point,
    pub y: i32,
    pub bridge: bool,
    pub pier: bool,
    pub sand: bool,
    pub tunnel: bool,
}

// Concurrent requests share one computation, without holding the index lock
// during terrain queries. Eviction changes cost only, never the chosen route.
struct Cache<K, V> {
    entries: BTreeMap<K, Arc<OnceLock<V>>>,
    order: VecDeque<K>,
}

impl<K: Ord + Copy, V> Cache<K, V> {
    fn new() -> Self {
        Self { entries: BTreeMap::new(), order: VecDeque::new() }
    }

    fn slot(&mut self, key: K, limit: usize) -> Arc<OnceLock<V>> {
        if let Some(slot) = self.entries.get(&key) {
            return slot.clone();
        }
        if self.order.len() >= limit && let Some(old) = self.order.pop_front() {
            self.entries.remove(&old);
        }
        self.order.push_back(key);
        self.entries.entry(key).or_default().clone()
    }
}

type Factory = dyn Fn() -> Option<Box<dyn Survey>> + Send + Sync;

pub struct Network {
    source: Box<Factory>,
    predict: Box<dyn Fn(Point) -> Point + Send + Sync>,
    villages: Mutex<Cache<Point, bool>>,
    verified: Mutex<Cache<Edge, bool>>,
    sectors: Mutex<Cache<Point, Vec<Edge>>>,
    roads: Mutex<Cache<(Edge, bool), Vec<Cell>>>,
}

fn distance2(a: Point, b: Point) -> i64 {
    let dx = i64::from(a[0]) - i64::from(b[0]);
    let dz = i64::from(a[1]) - i64::from(b[1]);
    dx * dx + dz * dz
}

fn within(p: Point, a: Point, b: Point) -> bool {
    (0..2).all(|i| (a[i].min(b[i])..=a[i].max(b[i])).contains(&p[i]))
}

// Relative neighbourhood graph over actual starts. Restrict witnesses to
// the endpoint sectors' rectangle so every chunk agrees about the same edge.
fn candidates(center: Point, sites: &[(Point, Point)]) -> Vec<Edge> {
    let mut links = Vec::new();
    for &(sa, a) in sites {
        for &(sb, b) in sites {
            if a >= b || !within(center, sa, sb)
                || (0..2).any(|i| (sa[i] - sb[i]).abs() > REACH)
            {
                continue;
            }
            let d = distance2(a, b);
            if d > MAX_LENGTH * MAX_LENGTH || d < (2 * APPROACH as i64 + 1).pow(2) {
                continue;
            }
            links.push((a, b));
        }
    }
    links.sort_unstable();
    links.dedup();
    links
}

impl Network {
    pub fn new(
        predict: impl Fn(Point) -> Point + Send + Sync + 'static,
        source: impl Fn() -> Option<Box<dyn Survey>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            source: Box::new(source),
            predict: Box::new(predict),
            villages: Mutex::new(Cache::new()),
            verified: Mutex::new(Cache::new()),
            sectors: Mutex::new(Cache::new()),
            roads: Mutex::new(Cache::new()),
        }
    }

    fn links(&self, center: Point) -> Arc<OnceLock<Vec<Edge>>> {
        let slot = self.sectors.lock().unwrap_or_else(|e| e.into_inner()).slot(center, 64);
        slot.get_or_init(|| {
            let mut sites = Vec::new();
            for x in center[0] - REACH..=center[0] + REACH {
                for z in center[1] - REACH..=center[1] + REACH {
                    let key = [x, z];
                    sites.push((key, (self.predict)(key)));
                }
            }
            candidates(center, &sites)
        });
        slot
    }

    // Start generation is considerably more expensive than predicting a
    // random-spread position. Pay for it lazily, only near a possible road.
    fn connects(&self, (a, b): Edge) -> bool {
        let slot = self.verified.lock().unwrap_or_else(|e| e.into_inner()).slot((a, b), 2048);
        *slot.get_or_init(|| {
            let Some(mut reader) = (self.source)() else { return false };
            let mut actual = |p| {
                let found = self.villages.lock().unwrap_or_else(|e| e.into_inner()).slot(p, 512);
                *found.get_or_init(|| reader.village(p))
            };
            if !actual(a) || !actual(b) { return false; }
            let sa = a.map(|v| v.div_euclid(SECTOR));
            let sb = b.map(|v| v.div_euclid(SECTOR));
            let distance = distance2(a, b);
            for x in sa[0].min(sb[0])..=sa[0].max(sb[0]) {
                for z in sa[1].min(sb[1])..=sa[1].max(sb[1]) {
                    let c = (self.predict)([x, z]);
                    if distance2(a, c) < distance && distance2(b, c) < distance && actual(c) {
                        return false;
                    }
                }
            }
            true
        })
    }

    pub fn chunk(&self, origin: Point, tunnels: bool) -> Vec<Cell> {
        if origin.iter().any(|v| v.unsigned_abs() > 30_000_000) {
            return Vec::new();
        }
        let lo = origin.map(|v| (v - PAD).div_euclid(SECTOR));
        let hi = origin.map(|v| (v + 15 + PAD).div_euclid(SECTOR));
        let mut edges = Vec::new();
        for x in lo[0]..=hi[0] {
            for z in lo[1]..=hi[1] {
                if let Some(links) = self.links([x, z]).get() {
                    edges.extend_from_slice(links);
                }
            }
        }
        edges.sort_unstable();
        edges.dedup();
        let mut out = BTreeMap::new();
        for (a, b) in edges {
            if !near(origin, a, b) || !self.connects((a, b)) {
                continue;
            }
            let slot = self.roads.lock().unwrap_or_else(|e| e.into_inner()).slot(((a, b), tunnels), 128);
            let road = slot.get_or_init(|| (self.source)().map_or_else(Vec::new, |mut reader| {
                route(&mut *reader, a, b, tunnels)
            }));
            for &cell in road {
                if (0..2).all(|i| (origin[i]..origin[i] + 16).contains(&cell.pos[i])) {
                    out.entry(cell.pos).or_insert(cell);
                }
            }
        }
        out.into_values().collect()
    }
}

fn near(origin: Point, a: Point, b: Point) -> bool {
    let d = [b[0] - a[0], b[1] - a[1]];
    let q = [origin[0] + 8 - a[0], origin[1] + 8 - a[1]];
    let len = distance2(a, b) as f64;
    let t = (f64::from(d[0] * q[0] + d[1] * q[1]) / len).clamp(0.0, 1.0);
    (0..2).all(|i| (f64::from(q[i]) - t * f64::from(d[i])).abs() <= f64::from(PAD + 13))
}

fn lerp(a: i32, b: i32, i: i32, n: i32) -> i32 {
    a + ((b - a) * i + n / 2).div_euclid(n)
}

// A* over cross-sections spaced at most eight blocks apart. Advancing one
// section costs at least ten, so the remaining-section heuristic is admissible.
// A bounded corridor caps a 2048-block edge at 1,285 terrain queries.
fn path(reader: &mut dyn Survey, a: Point, b: Point, tunnels: bool) -> Vec<(Point, Sample)> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let major = usize::from(d[1].abs() > d[0].abs());
    let length = d[major].abs();
    if !(1..=MAX_LENGTH as i32).contains(&length) {
        return Vec::new();
    }
    let count = ((length + STEP - 1) / STEP) as usize;
    let pos = |row: usize, lane: usize| {
        let mut p = std::array::from_fn(|i| lerp(a[i], b[i], row as i32, count as i32));
        p[1 - major] += (lane as i32 - MIDDLE as i32) * STEP;
        p
    };
    let mut samples = vec![[None; LANES]; count + 1];
    let mut cost = vec![[i32::MAX; LANES]; count + 1];
    let mut parent = vec![[MIDDLE; LANES]; count + 1];
    let mut open = BinaryHeap::new();
    cost[0][MIDDLE] = 0;
    samples[0][MIDDLE] = Some(reader.sample(a));
    open.push(Reverse((0, 0, 0usize, MIDDLE)));
    while let Some(Reverse((_, g, row, lane))) = open.pop() {
        if g != cost[row][lane] { continue; }
        let Some(Some(s)) = samples[row][lane] else { continue };
        if row == count {
            let mut answer = Vec::with_capacity(count + 1);
            let mut col = lane;
            for k in (0..=row).rev() {
                let Some(Some(height)) = samples[k][col] else { return Vec::new() };
                answer.push((pos(k, col), height));
                col = parent[k][col];
            }
            answer.reverse();
            return answer;
        }
        let next = row + 1;
        for l in lane.saturating_sub(1)..=(lane + 1).min(LANES - 1) {
            if l.abs_diff(MIDDLE) > count - next { continue; }
            let Some(t) = *samples[next][l].get_or_insert_with(|| reader.sample(pos(next, l))) else {
                continue;
            };
            let rise = (s.deck() - t.deck()).abs();
            let grade = if tunnels { (rise * 3).min(36) } else { rise * 4 };
            let bend = if l == lane { 0 } else { 6 };
            let wet = if t.water.is_some() { 8 } else { 0 };
            let distance = g + 10 + bend + grade + wet + l.abs_diff(MIDDLE) as i32;
            if distance < cost[next][l] {
                parent[next][l] = lane;
                cost[next][l] = distance;
                open.push(Reverse((distance + (count - next) as i32 * 10, distance, next, l)));
            }
        }
    }
    Vec::new()
}

fn route(reader: &mut dyn Survey, a: Point, b: Point, tunnels: bool) -> Vec<Cell> {
    let nodes = path(reader, a, b, tunnels);
    let mut line = Vec::new();
    for pair in nodes.windows(2) {
        let [(p, s), (q, t)] = [pair[0], pair[1]];
        let n = (q[0] - p[0]).abs().max((q[1] - p[1]).abs());
        for i in 0..n {
            let pos: Point = std::array::from_fn(|k| lerp(p[k], q[k], i, n));
            let sample = if 2 * i < n { s } else { t };
            line.push((pos, lerp(s.deck(), t.deck(), i, n), sample));
        }
    }
    if line.len() <= 2 * APPROACH { return Vec::new() }
    // Smooth ordinary rises. For tunnels use a wider window and cut through
    // short ridges. A separate lower envelope keeps bridge decks above water.
    let radius = if tunnels { 24 } else { 8 };
    let mut heights = Vec::with_capacity(line.len());
    let mut floor = Vec::with_capacity(line.len());
    let mut wet = 0;
    for (i, &(_, _, s)) in line.iter().enumerate() {
        wet = if s.water.is_some() { wet + 1 } else { 0 };
        if wet > MAX_BRIDGE { return Vec::new(); }
        let window = &line[i.saturating_sub(radius)..(i + radius + 1).min(line.len())];
        let avg = window.iter().map(|(_, y, _)| *y).sum::<i32>().div_euclid(window.len() as i32);
        heights.push(avg);
        floor.push(s.water.map_or(s.ground - if tunnels { 32 } else { 3 }, |y| y + 2));
    }
    // One block of elevation change per two centerline steps, in either
    // direction. Work in half-block units so short ramps are symmetric.
    for i in 0..line.len() {
        heights[i] = 2 * heights[i].max(floor[i]);
        floor[i] *= 2;
    }
    for i in 1..line.len() {
        floor[i] = floor[i].max(floor[i - 1] - 1);
        heights[i] = heights[i].min(heights[i - 1] + 1);
    }
    for i in (0..line.len() - 1).rev() {
        floor[i] = floor[i].max(floor[i + 1] - 1);
        heights[i] = heights[i].min(heights[i + 1] + 1);
    }
    let mut cells = BTreeMap::new();
    for i in APPROACH..line.len() - APPROACH {
        let (p, _, s) = line[i];
        let y = heights[i].max(floor[i]).div_euclid(2);
        let bridge = s.water.is_some();
        let tunnel = tunnels && !bridge && s.ground - y >= 4;
        for dx in -1..=1 {
            for dz in -1..=1 {
                let pos = [p[0] + dx, p[1] + dz];
                let width = dx * dx + dz * dz;
                let cell = Cell {
                    pos, y, bridge, tunnel, sand: s.sand,
                    pier: bridge && width == 0 && i % 6 == 0,
                };
                let entry = cells.entry(pos).or_insert((width, cell));
                if width < entry.0 { *entry = (width, cell); }
            }
        }
    }
    cells.into_values().map(|(_, cell)| cell).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Field(fn(i32, i32) -> Option<Sample>);
    impl Survey for Field {
        fn village(&mut self, _: Point) -> bool { true }
        fn sample(&mut self, [x, z]: Point) -> Option<Sample> { self.0(x, z) }
    }
    fn ground(y: i32) -> Sample { Sample { ground: y, water: None, sand: false } }

    #[test]
    fn intermediate_village_suppresses_the_direct_link() {
        let net = Network::new(
            |s| s.map(|x| x * SECTOR + 8),
            || Some(Box::new(Field(|_, _| Some(ground(64))))),
        );
        assert!(net.connects(([8, 8], [552, 8])));
        assert!(net.connects(([552, 8], [1096, 8])));
        assert!(!net.connects(([8, 8], [1096, 8])));
    }

    #[test]
    fn path_detours_around_bad_ground_and_is_bounded() {
        let mut world = Field(|x, z| if x == 40 && z.abs() < 7 { None } else { Some(ground(64)) });
        let path = path(&mut world, [0, 0], [80, 0], false);
        assert_eq!(path.len(), 11);
        assert!(path[5].0[1].abs() >= 7);
        assert!(route(&mut world, [0, 0], [2049, 0], false).is_empty());
    }

    #[test]
    fn bridge_clears_the_water_and_limits_the_span() {
        let mut river = Field(|x, _| Some(if (40..=72).contains(&x) {
            Sample { ground: 56, water: Some(62), sand: false }
        } else { ground(63) }));
        let road = route(&mut river, [0, 0], [112, 0], false);
        assert!(road.iter().any(|c| c.pier));
        assert!(road.iter().filter(|c| c.bridge).all(|c| c.y >= 64));
        let mut ocean = Field(|_, _| Some(Sample { ground: 32, water: Some(62), sand: false }));
        assert!(route(&mut ocean, [0, 0], [192, 0], false).is_empty());
    }

    #[test]
    fn tunnel_policy_and_ramps_are_explicit() {
        let mut ridge = Field(|x, _| Some(ground(if x == 64 { 80 } else { 64 })));
        let tunnel = route(&mut ridge, [0, 0], [128, 0], true);
        let hill = route(&mut ridge, [0, 0], [128, 0], false);
        assert!(tunnel.iter().any(|c| c.tunnel));
        assert!(!hill.iter().any(|c| c.tunnel));
        let profile: Vec<_> = tunnel.iter().filter(|c| c.pos[1] == 0).collect();
        assert!(profile.windows(3).all(|p| (p[0].y - p[2].y).abs() <= 1));
    }

    struct Plain(Arc<AtomicUsize>);
    impl Survey for Plain {
        fn village(&mut self, p: Point) -> bool {
            self.0.fetch_add(1, Ordering::Relaxed);
            matches!(p, [-200, 8] | [200, 8])
        }
        fn sample(&mut self, _: Point) -> Option<Sample> { Some(ground(64)) }
    }

    #[test]
    fn neighboring_workers_agree_at_negative_coordinates_and_share_queries() {
        let count = Arc::new(AtomicUsize::new(0));
        let queries = count.clone();
        let net = Network::new(
            |s| match s {
                [-1, 0] => [-200, 8],
                [0, 0] => [200, 8],
                other => other.map(|v| v * SECTOR + 256),
            },
            move || Some(Box::new(Plain(queries.clone()))),
        );
        let [a, b, duplicate] = std::thread::scope(|s| {
            let net = &net;
            let jobs = [-16, 0, -16].map(|x| s.spawn(move || net.chunk([x, 0], false)));
            jobs.map(|job| job.join().unwrap())
        });
        assert_eq!(a, duplicate);
        for (start, chunk) in [(-16, a), (0, b)] {
            assert_eq!(chunk.len(), 16 * 3);
            assert!(chunk.iter().all(|c| c.pos[0].div_euclid(16) == start / 16 && c.y == 64));
        }
        assert!((2..36).contains(&count.load(Ordering::Relaxed)));
        assert!(net.chunk([i32::MIN, 0], false).is_empty());
    }
}
