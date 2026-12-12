//! RoadWeaver 26.3. Native placement runs on Horizon's decoration workers.
pub mod plan;
mod place;

use mod_api::{
    BlockKey, BlockUpdateFlags, DatapackField, DatapackFieldKind, DatapackValue, FeatureContext,
    FeatureError, FeatureType, Hooks, LevelUnloadEvent, Registrar, RegistrationContext, ServerHost,
};
use place::{Block, Material};
use std::sync::{Arc, RwLock};

static ACTIVE: RwLock<Option<(i64, Arc<plan::Network>)>> = RwLock::new(None);

pub fn attach(
    seed: i64,
    predict: impl Fn(plan::Point) -> plan::Point + Send + Sync + 'static,
    open: impl Fn() -> Option<Box<dyn plan::Survey>> + Send + Sync + 'static,
) {
    let next = Arc::new(plan::Network::new(predict, open));
    *ACTIVE.write().unwrap_or_else(|e| e.into_inner()) = Some((seed, next));
}

pub fn detach() {
    *ACTIVE.write().unwrap_or_else(|e| e.into_inner()) = None;
}

struct Road {
    air: BlockKey,
    water: BlockKey,
    road: BlockKey,
    sandstone: BlockKey,
    planks: BlockKey,
    support: BlockKey,
    foundation: BlockKey,
    lining: BlockKey,
    earth: Vec<BlockKey>,
    plants: Vec<BlockKey>,
}

impl FeatureType for Road {
    fn place(
        &self,
        context: &mut dyn FeatureContext,
        [x, _, z]: [i32; 3],
    ) -> Result<bool, FeatureError> {
        // The placed feature has no horizontal scattering, so it only ever
        // owns the 16x16 square starting at the decoration origin.
        if x.rem_euclid(16) != 0 || z.rem_euclid(16) != 0 { return Ok(false); }
        let (Some(seed), Some(min), Some(max)) = (context.seed(), context.min_y(), context.max_y())
        else { return Ok(false) };
        let Some((bound, network)) = ACTIVE.read().unwrap_or_else(|e| e.into_inner()).clone()
        else { return Ok(false) };
        if seed != bound { return Ok(false); }
        let tunnels = matches!(context.config().get("tunnels"), Some(DatapackValue::Bool(true)));
        let flags = BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS;
        let mut placed = false;
        for cell in network.chunk([x, z], tunnels) {
            let [bx, bz] = cell.pos;
            let Some(changes) = place::column(cell, min, max, |y| {
                let state = context.block([bx, y, bz])?;
                let key = state.block();
                Some(if context.is_air(state) {
                    Block::Empty
                } else if key == self.water {
                    Block::Water
                } else if self.earth.contains(&key) {
                    Block::Earth
                } else if self.plants.contains(&key) {
                    Block::Plant
                } else {
                    Block::Protected
                })
            }) else { continue };
            if !changes.iter().all(|(y, _)| context.ensure_can_write([bx, *y, bz])) {
                continue;
            }
            for (y, material) in changes {
                let key = match material {
                    Material::Air => self.air,
                    Material::Road => self.road,
                    Material::Sandstone => self.sandstone,
                    Material::Planks => self.planks,
                    Material::Support => self.support,
                    Material::Foundation => self.foundation,
                    Material::Lining => self.lining,
                };
                let state = context.state(key);
                placed |= context.set_block([bx, y, bz], state, flags);
            }
        }
        Ok(placed)
    }
}

#[derive(Default)]
struct RoadWeaver;

#[mod_api::horizon_mod]
impl Hooks for RoadWeaver {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let mut key = |name: &str| r.block_key(&format!("minecraft:{name}"));
        let road = Road {
            air: key("air"),
            water: key("water"),
            road: key("stone_bricks"),
            sandstone: key("cut_sandstone"),
            planks: key("oak_planks"),
            support: key("oak_log"),
            foundation: key("cobblestone"),
            lining: key("stone_bricks"),
            earth: [
                "grass_block", "dirt", "coarse_dirt", "podzol", "rooted_dirt", "mud", "clay",
                "sand", "red_sand", "sandstone", "red_sandstone", "gravel", "stone", "andesite",
                "granite", "diorite", "tuff", "deepslate", "terracotta", "snow_block", "mycelium",
            ].map(&mut key).to_vec(),
            plants: [
                "short_grass", "tall_grass", "snow", "fern", "large_fern", "dandelion",
                "poppy", "dead_bush", "oak_leaves", "spruce_leaves", "birch_leaves",
                "acacia_leaves", "dark_oak_leaves", "jungle_leaves", "cherry_leaves",
            ].map(&mut key).to_vec(),
        };
        r.register_feature_type("road_feature", vec![
            DatapackField::with_default("tunnels", DatapackFieldKind::Bool, DatapackValue::Bool(false)),
        ], road);
    }

    fn level_unload(&self, _: &mut dyn ServerHost, event: &mut LevelUnloadEvent<'_>) {
        if event.dimension == "minecraft:overworld" { detach(); }
    }
}
