// How players' hops are drawn in a networked game, where another window's hop is first seen partway through (its
// input arrived late) and a rollback can change or undo a hop already being drawn. See docs/rollback.md.
//
// Constant length hops (HopDrawing::Constant), one rule for every player: a hop first seen s of the way through
// (0 to 1) is drawn from min(s, 1/2): the first half in step with the simulation, the second half slowed so the hop
// is on screen for exactly its length from when it's seen. Its first half is what the simulation's pushes depend
// on (a player hopping away can be pushed until halfway); past halfway a player counts as on the target, so drawing
// the second half late, even after the simulation has landed them, doesn't misdraw anything a push depends on.
// A hop seen at its start (every one of this window's own) is drawn exactly as the simulation has it.

use crossy_multi_core::math::V2;
use crossy_multi_core::player::{PlayerStatePublic, MOVE_TICKS, PUSHED_MOVE_TICKS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HopDrawing {
    // As the simulation has them: a hop seen late jumps in partway.
    Raw,
    // Other windows' players: a hop seen late is drawn from where the player was over the ticks it has left.
    Smooth,
    // Every player: the rule above.
    Constant,
}

impl HopDrawing {
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("raw") {
            return Some(HopDrawing::Raw);
        }
        if s.eq_ignore_ascii_case("smooth") {
            return Some(HopDrawing::Smooth);
        }
        if s.eq_ignore_ascii_case("constant") {
            return Some(HopDrawing::Constant);
        }
        None
    }

    pub fn name(self) -> &'static str {
        match self {
            HopDrawing::Raw => "raw",
            HopDrawing::Smooth => "smooth",
            HopDrawing::Constant => "constant",
        }
    }

    // What a player draws with in a networked game drawing hops this way: smoothing is only for other windows'.
    pub fn for_player(self, is_local: bool) -> Self {
        match self {
            HopDrawing::Smooth if is_local => HopDrawing::Raw,
            other => other,
        }
    }
}

// Further than this (in tiles, either way) is somewhere else: a log moves less than this a tick.
const SAME_PLACE_TILES: f32 = 0.5;

fn same_place(a: V2, b: V2) -> bool {
    (a.x - b.x).abs() <= SAME_PLACE_TILES && (a.y - b.y).abs() <= SAME_PLACE_TILES
}

// A hop's length in ticks: being pushed is quicker.
pub fn hop_ticks(state: &PlayerStatePublic) -> f32 {
    if state.pushed_by >= 0 {
        PUSHED_MOVE_TICKS as f32
    }
    else {
        MOVE_TICKS as f32
    }
}

// How far through its hop the simulation has a player, 0 to 1.
pub fn sim_progress(state: &PlayerStatePublic) -> f32 {
    (1.0 - state.remaining_move_ticks as f32 / hop_ticks(state)).clamp(0.0, 1.0)
}

// Where the simulation has a player, partway along a hop.
pub fn sim_pos(state: &PlayerStatePublic) -> V2 {
    let from = V2::new(state.x as f32, state.y as f32);
    if !state.moving {
        return from;
    }
    let to = V2::new(state.t_x as f32, state.t_y as f32);
    from + (to - from) * sim_progress(state)
}

// A constant length hop being drawn (HopDrawing::Constant), in tiles.
#[derive(Debug, Default, Clone, Copy)]
pub struct ConstantHop {
    // The simulation's hop as last seen: whether moving, its target, and its ticks left (to tell a new hop).
    seen_moving: bool,
    seen_target: V2,
    seen_remaining: u32,
    // The simulation frame last seen: drawn hops move on as the simulation does (not while a session stalls).
    seen_frame: u32,

    pub drawing: bool,
    // Where the hop goes, kept up with the simulation (a target on a log moves with it).
    to: V2,
    // Where it started, from the target: the start is gone from the simulation's state once it lands, so it goes
    // where the target goes. @Incomplete: on and off logs the start drifts with the target.
    from_offset: V2,
    // How far through the hop it's drawn, 0 to 1, and the hop's length in ticks.
    pub progress: f32,
    ticks: f32,
    // Progress a tick past halfway.
    tail_rate: f32,
    // The simulation has started another hop from this one's target: drawn once this one lands.
    next_waiting: bool,
}

impl ConstantHop {
    // A tick: follows the simulation's player (its state at `frame`, the present) and moves the drawn hop on by the
    // frames the simulation has. True while a hop is being drawn (at pos(), progress); otherwise the player is drawn
    // standing.
    pub fn tick(&mut self, state: &PlayerStatePublic, frame: u32, drawn_pos: V2) -> bool {
        // Up to a hop's worth (a new game's frames start again).
        let frames = frame.saturating_sub(self.seen_frame).min(MOVE_TICKS) as f32;
        self.seen_frame = frame;

        let from = V2::new(state.x as f32, state.y as f32);
        let target = V2::new(state.t_x as f32, state.t_y as f32);
        let new_hop = state.moving && (!self.seen_moving
            || state.remaining_move_ticks > self.seen_remaining
            || !same_place(target, self.seen_target));
        self.seen_moving = state.moving;
        self.seen_target = target;
        self.seen_remaining = state.remaining_move_ticks;

        // Landed last tick: start the hop that was waiting, if the simulation still has it.
        let mut just_started = false;
        if self.drawing && self.progress >= 1.0 {
            self.drawing = false;
            if self.next_waiting {
                self.next_waiting = false;
                if state.moving {
                    self.start(self.to, target, sim_progress(state), hop_ticks(state));
                    just_started = true;
                }
                else if !same_place(from, self.to) {
                    // The simulation's landed it already.
                    self.start(self.to, from, 1.0, MOVE_TICKS as f32);
                    just_started = true;
                }
            }
        }

        if !self.drawing {
            if new_hop && !just_started {
                self.start(from, target, sim_progress(state), hop_ticks(state));
                just_started = true;
            }
        }
        else if new_hop && !self.next_waiting && same_place(from, self.to) {
            // The next hop from where this one lands (hopping again, a slide on the ice, a push): after this one.
            self.next_waiting = true;
        }
        else if new_hop && !self.next_waiting {
            // A different hop (a rollback changed it, or a push sent them elsewhere): from where they're drawn.
            self.start(drawn_pos, target, sim_progress(state), hop_ticks(state));
            just_started = true;
        }
        else if self.next_waiting {
            // This hop's target is where the waiting hop starts.
            if state.moving {
                self.to = from;
            }
            else if same_place(from, self.to) {
                // A rollback undid the waiting hop.
                self.next_waiting = false;
                self.to = from;
            }
        }
        else if state.moving {
            self.to = target;
        }
        else if same_place(from, self.to) {
            // Landed: drawn landing still (on a log, the target moves with it).
            self.to = from;
        }
        else {
            // Neither going there nor there: a rollback undid the hop.
            self.drawing = false;
        }

        if self.drawing && !just_started {
            self.advance(frames);
        }
        self.drawing
    }

    // Starts drawing a hop seen `seen` of the way through (0 to 1).
    fn start(&mut self, from: V2, to: V2, seen: f32, ticks: f32) {
        let drawn_from = seen.min(0.5);
        self.drawing = true;
        self.next_waiting = false;
        self.to = to;
        self.from_offset = from - to;
        self.progress = drawn_from;
        self.ticks = ticks;
        // The first half in step with the simulation, then the second half over what's left of the hop's length.
        self.tail_rate = 0.5 / ((0.5 + drawn_from) * ticks);
    }

    fn advance(&mut self, frames: f32) {
        let mut tick = frames;
        if self.progress < 0.5 {
            let to_half = (0.5 - self.progress) * self.ticks;
            if tick <= to_half {
                self.progress += tick / self.ticks;
                tick = 0.0;
            }
            else {
                self.progress = 0.5;
                tick -= to_half;
            }
        }
        self.progress = (self.progress + tick * self.tail_rate).min(1.0);
        // Rounding: a hop seen at its start lands on the same tick as the simulation's.
        if self.progress > 1.0 - 1e-4 {
            self.progress = 1.0;
        }
    }

    pub fn pos(&self) -> V2 {
        self.to + self.from_offset * (1.0 - self.progress)
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests;
