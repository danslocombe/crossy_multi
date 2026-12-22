use crossy_multi_core::{GameState, PlayerInputs};
use crossy_multi_core::crossy_ruleset::GameConfig;
use crossy_multi_core::map::Map;
use crossy_multi_core::sim::Sim;
use crossy_multi_core::events::Event;

// The game over time: the current (top) state and its map, and the states and inputs of the last `history` frames,
// so the inputs of any of those frames can be corrected and the frames after replayed.
//
// Frame f's inputs advance the state after frame f - 1 to the state after frame f. Correcting frame f's inputs
// needs the state after f - 1, so the frames that can be corrected are top - history + 1 to top.
#[derive(Debug, Clone)]
pub struct Timeline {
    sim : Sim,
    history : u32,
    // The frame of the state the timeline started from: nothing before it is kept.
    start : u32,
    // states[f % history]: the state after frame f, for f from top - history to top - 1 (the top state is sim's).
    states : Vec<GameState>,
    // inputs[f % history]: the inputs that advanced the state to frame f, for f from top - history + 1 to top.
    inputs : Vec<PlayerInputs>,
    // events[f % history]: what happened in frame f (core's events.rs), kept like inputs. A replay makes them again.
    events : Vec<Vec<Event>>,
    // The earliest frame whose inputs were corrected since the last replay.
    first_corrected : Option<u32>,
}

impl Timeline {
    pub fn new(state : GameState, map : Map, history : u32) -> Self {
        assert!(history >= 1);
        let len = history as usize;
        Self {
            states : vec![state.clone(); len],
            inputs : vec![PlayerInputs::default(); len],
            events : vec![Vec::new(); len],
            start : state.frame_id,
            sim : Sim::new(state, map),
            history,
            first_corrected : None,
        }
    }

    // A local game: nothing to correct, so only the last frame is kept.
    pub fn from_seed(config : GameConfig, seed : &str) -> Self {
        Self::new(GameState::new(config), Map::new(seed), 1)
    }

    pub fn top_state(&self) -> &GameState {
        &self.sim.state
    }

    // Changes made here are kept: the top state is only copied into the history when the next frame is simulated.
    // Avoid outside dev tools: nothing changed this way can be replayed.
    pub fn top_state_mut_unsafe(&mut self) -> &mut GameState {
        &mut self.sim.state
    }

    pub fn top_frame(&self) -> u32 {
        self.sim.state.frame_id
    }

    pub fn map(&self) -> &Map {
        &self.sim.map
    }

    // The map, to change (which flies arena it plays: the console's arena). Local games only: a networked game's peers
    // would each play their own.
    pub fn map_mut_unsafe(&mut self) -> &mut Map {
        &mut self.sim.map
    }

    pub fn history(&self) -> u32 {
        self.history
    }

    // The state after a frame, if it's the top or still kept.
    pub fn state_at(&self, frame : u32) -> Option<&GameState> {
        let top = self.top_frame();
        if frame == top {
            return Some(&self.sim.state);
        }
        if frame >= self.oldest_frame() && frame < top {
            let state = &self.states[frame as usize % self.states.len()];
            debug_assert_eq!(state.frame_id, frame);
            return Some(state);
        }
        None
    }

    // The inputs that advanced the state to a frame, if still kept.
    pub fn inputs_at(&self, frame : u32) -> Option<&PlayerInputs> {
        if self.can_correct(frame) {
            Some(&self.inputs[frame as usize % self.inputs.len()])
        }
        else {
            None
        }
    }

    // What happened in a frame (its state is the one after it), if still kept: the same frames as inputs_at.
    pub fn events_at(&self, frame : u32) -> Option<&[Event]> {
        if self.can_correct(frame) {
            Some(&self.events[frame as usize % self.events.len()])
        }
        else {
            None
        }
    }

    pub fn can_correct(&self, frame : u32) -> bool {
        frame > self.oldest_frame() && frame <= self.top_frame()
    }

    // The earliest frame whose state is still kept.
    pub fn oldest_frame(&self) -> u32 {
        let top = self.top_frame();
        if top >= self.start + self.history {
            top - self.history
        }
        else {
            self.start
        }
    }

    // Simulates the next frame.
    pub fn tick(&mut self, inputs : PlayerInputs) {
        assert!(self.first_corrected.is_none(), "tick before replaying corrected inputs");
        self.advance(inputs);
    }

    fn advance(&mut self, inputs : PlayerInputs) {
        let top = self.top_frame();
        let len = self.states.len();
        self.states[top as usize % len].clone_from(&self.sim.state);
        self.inputs[(top + 1) as usize % len].clone_from(&inputs);
        self.sim.tick(inputs);
        self.events[(top + 1) as usize % len].clone_from(&self.sim.events);
    }

    // Replaces the inputs a simulated frame used. Returns whether they changed; if so, replay() re-simulates from
    // that frame. Panics for a frame that can't be corrected (see can_correct).
    pub fn correct_inputs(&mut self, frame : u32, inputs : &PlayerInputs) -> bool {
        assert!(self.can_correct(frame), "can't correct frame {} (top {}, history {})", frame, self.top_frame(), self.history);
        let slot = frame as usize % self.inputs.len();
        if self.inputs[slot] == *inputs {
            return false;
        }

        self.inputs[slot].clone_from(inputs);
        self.first_corrected = match self.first_corrected {
            Some(first) => Some(first.min(frame)),
            None => Some(frame),
        };
        true
    }

    pub fn needs_replay(&self) -> bool {
        self.first_corrected.is_some()
    }

    // Goes back to the state before the earliest corrected frame and re-simulates up to the top with the inputs as
    // they are now. Returns the number of frames re-simulated (0 if nothing was corrected).
    pub fn replay(&mut self) -> u32 {
        let first = match self.first_corrected.take() {
            Some(first) => first,
            None => return 0,
        };

        let top = self.top_frame();
        let restore = first - 1;
        let len = self.states.len();
        self.sim.state.clone_from(&self.states[restore as usize % len]);
        debug_assert_eq!(self.sim.state.frame_id, restore);

        while self.top_frame() < top {
            let inputs = self.inputs[(self.top_frame() + 1) as usize % len].clone();
            self.advance(inputs);
        }

        top - restore
    }

    // Shows another state as the top (a networked client mirrors its session's present, which owns the real
    // timeline). Nothing before it is kept: no earlier states, inputs or events, and nothing can be corrected.
    pub fn show_state(&mut self, state : &GameState) {
        self.sim.set_state(state);
        self.start = state.frame_id;
        self.first_corrected = None;
    }
}

#[cfg(test)]
mod tests;
