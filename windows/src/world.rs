// Scene-lifetime client state: everything belonging to one SceneKey (one round, lobby or flies scene). A new
// SceneState is made when SceneKey changes, so nothing inside needs remembering to clear. Persistent UI/session
// state (reactions, camera, input, big text, visual effects) and GPU resources (gfx.rs) live outside it, but for the
// textures each road's air owns (road_air::AirBlock), which are unloaded with it. See docs/client-lifetimes.md.

use crossy_multi_core::crossy_ruleset::SceneKey;

use crate::entities::{EntityManager, PropController};
use crate::fire_biome::FireBiomeFoliage;
use crate::fire_air::FireBiomeAirState;
use crate::grass::GrassField;
use crate::river_life::RiverLife;
use crate::road_air::RoadAirState;
use crate::snow::SnowState;
use crate::water::WaterState;
use crate::wear::Wear;

pub struct SceneWorld {
    pub entities: EntityManager,
    pub prop_controller: PropController,
    pub water: WaterState,
    pub river_life: RiverLife,
    pub grass: GrassField,
    pub fire_biome_foliage: FireBiomeFoliage,
    pub fire_air: FireBiomeAirState,
    pub wear: Wear,
    pub snow: SnowState,
    pub road_air: RoadAirState,
}

impl SceneWorld {
    pub fn new() -> Self {
        Self {
            entities: EntityManager::new(),
            prop_controller: PropController::new(),
            water: WaterState::new(),
            river_life: RiverLife::new(),
            grass: GrassField::new(),
            fire_biome_foliage: FireBiomeFoliage::new(),
            fire_air: FireBiomeAirState::new(),
            wear: Wear::new(),
            snow: SnowState::new(),
            road_air: RoadAirState::new(),
        }
    }
}

pub struct SceneState {
    pub key: SceneKey,
    pub world: SceneWorld,
}

impl SceneState {
    pub fn new(key: SceneKey) -> Self {
        Self {
            key,
            world: SceneWorld::new(),
        }
    }
}
