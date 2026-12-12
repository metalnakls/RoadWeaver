// Compiled in Horizon's game mirror. Never ask the live chunk manager to load terrain.
use horizon_client::{streaming::ChunkGenerator, vanillagen::VanillaTerrain};
use horizon_core::{position::ChunkPos, random::{LegacyRandom, RandomSource, WorldgenRandom}};
use horizon_world::worldgen::generator::GeneratorWorker;
use roadweaver::plan::{Point, Sample, Survey};
use std::sync::Arc;

struct Reader {
    worker: GeneratorWorker,
    terrain: Arc<VanillaTerrain>,
}

impl Survey for Reader {
    fn village(&mut self, [x, z]: Point) -> bool {
        self.worker.structure_starts(ChunkPos::new(x >> 4, z >> 4))
            .iter().any(|start| matches!(start.name.as_str(),
                "minecraft:village_plains" | "minecraft:village_desert" |
                "minecraft:village_savanna" | "minecraft:village_snowy" |
                "minecraft:village_taiga"
            ))
    }

    fn sample(&mut self, [x, z]: Point) -> Option<Sample> {
        let s = self.worker.surface_sample(x, z)?;
        let data = self.terrain.generator_data();
        if let Some((_, fluid)) = s.water
            && data.registry().default_state("minecraft:water") != Some(fluid)
        {
            return None;
        }
        let biome = data.biome_name(s.biome);
        Some(Sample {
            ground: s.height - 1,
            water: s.water.map(|(top, _)| top - 1),
            sand: biome.ends_with("desert") || biome.ends_with("badlands"),
        })
    }
}

pub fn bind(seed: i64, locator: Option<&Arc<VanillaTerrain>>) {
    let Some(terrain) = locator else {
        roadweaver::detach();
        return;
    };
    let weak = Arc::downgrade(terrain);
    // 26.3 minecraft:villages, linear spread, 34 chunks with separation 8.
    // A predicted position alone never authorizes a road.
    let predict = move |[x, z]: Point| {
        let mut random = WorldgenRandom::new(LegacyRandom::new(0));
        random.set_large_feature_with_salt(seed, x, z, 10_387_312);
        [x, z].map(|s| (s * 34 + random.next_int_bound(26).unwrap_or(0)) * 16 + 8)
    };
    roadweaver::attach(seed, predict, move || {
        let terrain = weak.upgrade()?;
        let worker = terrain.worker();
        Some(Box::new(Reader { worker, terrain }))
    });
}
