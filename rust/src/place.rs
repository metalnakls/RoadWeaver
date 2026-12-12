//! Validate every block in a column before changing any of it.
use super::plan::Cell;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Block {
    Empty,
    Plant,
    Earth,
    Water,
    Protected,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Material {
    Air,
    Road,
    Sandstone,
    Planks,
    Support,
    Foundation,
    Lining,
}

pub fn column(
    cell: Cell,
    min: i32,
    max: i32,
    mut read: impl FnMut(i32) -> Option<Block>,
) -> Option<Vec<(i32, Material)>> {
    let deck = cell.y;
    let height = if cell.tunnel { 5 } else { 4 };
    if deck <= min || deck + height + 1 > max { return None; }
    let mut writes = Vec::new();
    let mut roof = false;
    for y in deck + 1..=deck + height {
        match read(y)? {
            Block::Empty => {}
            Block::Plant => writes.push((y, Material::Air)),
            Block::Earth if !cell.bridge => {
                roof = y == deck + height;
                writes.push((y, Material::Air));
            }
            _ => return None,
        }
    }
    if roof {
        if !cell.tunnel || read(deck + height + 1)? != Block::Earth { return None; }
        writes.push((deck + height + 1, Material::Lining));
    }
    match read(deck)? {
        Block::Protected | Block::Water => return None,
        Block::Earth if cell.bridge => return None,
        _ => {}
    }
    if !cell.bridge || cell.pier {
        let limit = if cell.pier { 20 } else { 8 };
        let mut supported = false;
        for depth in 1..=limit + 1 {
            let y = deck - depth;
            if y < min { break; }
            match read(y)? {
                Block::Earth => {
                    supported = true;
                    break;
                }
                Block::Water if !cell.pier => return None,
                Block::Protected => return None,
                _ if depth <= limit => writes.push((y, if cell.pier {
                    Material::Support
                } else {
                    Material::Foundation
                })),
                _ => break,
            }
        }
        // A bridge may span deep water without a pillar. Do not leave a
        // hanging pillar or lay an unsupported land road over a cavern.
        if !supported {
            if !cell.bridge { return None; }
            writes.retain(|(_, m)| *m != Material::Support);
        }
    }
    let material = if cell.bridge {
        Material::Planks
    } else if cell.sand {
        Material::Sandstone
    } else {
        Material::Road
    };
    writes.push((deck, material));
    Some(writes)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn road() -> Cell {
        Cell { pos: [0, 0], y: 64, pier: false, bridge: false, sand: false, tunnel: false }
    }

    #[test]
    fn no_partial_excavation_of_protected_or_out_of_range_columns() {
        let cell = road();
        for bad in [Block::Protected, Block::Water] {
            assert_eq!(column(cell, -64, 319, |y| Some(if y == 67 { bad } else { Block::Earth })), None);
        }
        assert!(column(cell, -64, 68, |_| panic!("outside world")).is_none());
        assert!(column(cell, -64, 319, |_| Some(Block::Empty)).is_none());
    }

    #[test]
    fn desert_approach_clears_grass_and_fills_only_to_the_first_solid_block() {
        let cell = Cell { sand: true, ..road() };
        let writes = column(cell, -64, 319, |y| Some(match y {
            65 => Block::Plant,
            ..=61 => Block::Earth,
            _ => Block::Empty,
        })).unwrap();
        assert_eq!(writes, [
            (65, Material::Air), (63, Material::Foundation),
            (62, Material::Foundation), (64, Material::Sandstone),
        ]);
    }

    #[test]
    fn bridge_piers_stop_at_soil_and_never_hang() {
        let cell = Cell { bridge: true, pier: true, ..road() };
        for bed in [20, 59] {
            let writes = column(cell, -64, 319, |y| Some(if y <= bed { Block::Earth }
                else if y <= 62 { Block::Water } else { Block::Empty })).unwrap();
            assert!(writes.contains(&(64, Material::Planks)));
            assert_eq!(writes.iter().filter(|(_, m)| *m == Material::Support).count(), if bed == 59 { 4 } else { 0 });
        }
    }

    #[test]
    fn tunnel_clears_five_blocks_and_lines_the_ceiling() {
        let cell = Cell { tunnel: true, ..road() };
        let writes = column(cell, -64, 319, |_| Some(Block::Earth)).unwrap();
        assert_eq!(writes.iter().filter(|(_, m)| *m == Material::Air).count(), 5);
        assert!(writes.contains(&(70, Material::Lining)));
        assert!(column(road(), -64, 319, |_| Some(Block::Earth)).is_none());
    }
}
