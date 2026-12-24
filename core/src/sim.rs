use crate::crossy_ruleset::GameConfig;
use crate::map::Map;
use crate::game::*;
use crate::events::Event;

// A game state and the map it reads, stepped a tick at a time. Keeps no history: rolling back and replaying is the
// rollback crate's Timeline, which is built on this.
#[derive(Debug, Clone)]
pub struct Sim {
    pub state : GameState,
    pub map : Map,
    // What happened in the last tick (events.rs); empty after set_state.
    pub events : Vec<Event>,
}

impl Sim {
    pub fn new(state : GameState, map : Map) -> Self {
        let mut sim = Self { state, map, events : Vec::new() };
        sim.generate_map_ahead();
        sim
    }

    pub fn from_seed(config : GameConfig, seed : &str) -> Self {
        Self::new(GameState::new(config), Map::new(seed))
    }

    // One tick of the simulation.
    pub fn tick(&mut self, inputs : PlayerInputs) {
        self.events.clear();
        self.state = self.state.simulate_events(Some(inputs), &self.map, &mut self.events);
        self.generate_map_ahead();
    }

    // Replaces the state with another (from elsewhere: a rollback session's present), generating the map ahead of it.
    pub fn set_state(&mut self, state : &GameState) {
        self.state.clone_from(state);
        self.events.clear();
        self.generate_map_ahead();
    }

    // The map is only generated here, between ticks (the simulation and everything else only read it): far enough
    // above the state's screen for anything to read until the next tick. See map::GENERATE_AHEAD_ROWS. Map rows depend
    // only on the seed, round and row, so going back to an earlier state (a rollback) needs nothing from the map.
    fn generate_map_ahead(&mut self) {
        let block_stages = self.state.rules_state.config.block_stages;
        self.map.generate_ahead_with_stages(self.state.get_round_id(), self.state.rules_state.fst.get_screen_y(), block_stages);
    }
}

#[cfg(test)]
mod tests;
