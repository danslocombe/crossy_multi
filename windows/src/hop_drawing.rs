// How players' hops are drawn in a networked game, where another window's hop is first seen partway through (its
// input arrived late) and a rollback can change or undo a hop already being drawn. See docs/rollback.md.
//
// Constant length hops (HopDrawing::Constant), one rule for every player: a hop first seen s of the way through
// (0 to 1) is drawn from min(s, 1/2) to its end at a steady speed, on screen for exactly its length from when it's
// seen. Past halfway a player counts as on the target (pushes push them from there), so drawing the second half
// late, even after the simulation has landed them, doesn't misdraw anything a push depends on; before halfway the
// drawn hop trails the simulation by at most 1/16 of a tile. A hop seen at its start (every one of this window's
// own) is drawn exactly as the simulation has it.
//
// Every move is drawn as a hop: one the simulation made entirely between two frames seen (a hop seen 8 frames late,
// a push 6, both common at 60-100ms one way) is drawn as a hop seen once it was over, and moves made while a hop's
// still being drawn queue behind it (path). Only a move further than a hop (a new round's start line) jumps.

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

// Whether a player's hop is their own (not a push).
pub fn own_hop(state: &PlayerStatePublic) -> bool {
    state.pushed_by < 0
}

// Which way a hop `dx` tiles across turns a player to face (x_flip: true facing left), if it does: hops straight
// up or down don't (onto or off a log they can be a little sideways).
pub fn facing(dx: f32) -> Option<bool> {
    if dx < -0.5 {
        Some(true)
    }
    else if dx > 0.5 {
        Some(false)
    }
    else {
        None
    }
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

// A hop's worth: a move to somewhere no further than this (in tiles, either way) the simulation made between
// frames this saw is drawn as a hop; anything further (a new round's start line) is a jump.
const HOP_TILES: f32 = 1.5;

fn within_a_hop(a: V2, b: V2) -> bool {
    (a.x - b.x).abs() <= HOP_TILES && (a.y - b.y).abs() <= HOP_TILES
}

// Landing points of moves the simulation made that weren't seen, queued behind the hop being drawn. A session
// predicts at most a few frames past what it's heard, so a couple is plenty.
const MAX_PATH: usize = 3;

// A constant length hop being drawn (HopDrawing::Constant), in tiles, and the path the simulation has taken since.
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
    // How far through the hop it's drawn, 0 to 1, and how much further a tick.
    pub progress: f32,
    rate: f32,
    // Where the simulation landed after this hop's target that this never saw it hop to (its input arrived after
    // the whole move, or a push came and went), in order: each drawn as a hop after this one lands, then whatever
    // the simulation is doing from the last.
    path: [V2; MAX_PATH],
    path_len: usize,
    // Whether the hop being drawn turns the player to face its way: their own hops do (and moves that weren't seen,
    // most of which are), pushes and going back after an undone hop don't.
    turns: bool,
    // A hop started being drawn this tick.
    started: bool,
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

        // Landed last tick: what's next starts from the landing.
        let mut drawn = drawn_pos;
        if self.drawing && self.progress >= 1.0 {
            self.drawing = false;
            drawn = self.to;
        }

        let mut just_started = false;
        if self.drawing {
            just_started = self.follow(state, from, target, drawn);
        }
        if !self.drawing {
            just_started = self.start_next(state, from, target, drawn);
        }

        if self.drawing && !just_started {
            self.advance(frames);
        }
        self.started = self.drawing && just_started;
        self.drawing
    }

    // Where the drawn hop goes and then the path after it: where what's next starts.
    fn path_end(&self) -> V2 {
        if self.path_len > 0 {
            self.path[self.path_len - 1]
        }
        else {
            self.to
        }
    }

    // While a hop's drawn: keeps up with what the simulation does next. True if it started another hop.
    fn follow(&mut self, state: &PlayerStatePublic, from: V2, target: V2, drawn: V2) -> bool {
        let start = self.to + self.from_offset;

        // Still on the hop being drawn (its target on a log moves with the log).
        if self.path_len == 0 && state.moving && same_place(target, self.to) && !same_place(from, self.to) {
            self.to = target;
            return false;
        }

        // Standing where the path ends, or hopping on from there: drawn once the path's drawn.
        let end = self.path_end();
        if same_place(from, end) {
            if self.path_len > 0 {
                self.path[self.path_len - 1] = from;
            }
            else {
                self.to = from;
            }
            return false;
        }

        // Back somewhere on the path: a rollback took back the moves after it.
        if same_place(from, self.to) {
            self.path_len = 0;
            self.to = from;
            return false;
        }
        for i in 0..self.path_len {
            if same_place(from, self.path[i]) {
                self.path_len = i + 1;
                return false;
            }
        }

        if self.path_len == 0 && same_place(from, start) {
            if state.moving {
                // Another hop from the same place (a rollback changed it, or a push sent them elsewhere): from where
                // they're drawn.
                self.start(drawn, target, sim_progress(state), hop_ticks(state), own_hop(state));
            }
            else {
                // A rollback undid the hop: back to where they stand (not turning to face that way).
                self.start(drawn, from, 0.0, MOVE_TICKS as f32, false);
            }
            return true;
        }

        // A move from the path's end that wasn't seen (it came and went between frames seen): drawn after.
        if within_a_hop(from, end) && self.path_len < MAX_PATH {
            self.path[self.path_len] = from;
            self.path_len += 1;
            return false;
        }

        // Somewhere else entirely (a new round): drawn there.
        self.drawing = false;
        self.path_len = 0;
        false
    }

    // Nothing drawn: starts the next hop, if there is one. True if it did.
    fn start_next(&mut self, state: &PlayerStatePublic, from: V2, target: V2, drawn: V2) -> bool {
        if self.path_len > 0 {
            // The next move the simulation made unseen: drawn as a hop seen once it was over.
            let next = self.path[0];
            for i in 1..self.path_len {
                self.path[i - 1] = self.path[i];
            }
            self.path_len -= 1;
            self.start(drawn, next, 1.0, MOVE_TICKS as f32, true);
            return true;
        }

        if same_place(from, drawn) {
            if state.moving {
                self.start(drawn, target, sim_progress(state), hop_ticks(state), own_hop(state));
                return true;
            }
            return false;
        }

        if within_a_hop(from, drawn) {
            // The simulation moved without this seeing it go (its input arrived after the whole move): drawn as a
            // hop seen once it was over. If it's hopping on from there, that's drawn after.
            self.start(drawn, from, 1.0, MOVE_TICKS as f32, true);
            return true;
        }

        // Somewhere else entirely (a new round): drawn there, standing.
        false
    }

    // Starts drawing a hop seen `seen` of the way through (0 to 1): from min(seen, 1/2) to the end, at a steady
    // speed, over the hop's length. turns: whether the player turns to face the way it goes.
    fn start(&mut self, from: V2, to: V2, seen: f32, ticks: f32, turns: bool) {
        let drawn_from = seen.min(0.5);
        self.drawing = true;
        self.turns = turns;
        self.to = to;
        self.from_offset = from - to;
        self.progress = drawn_from;
        self.rate = (1.0 - drawn_from) / ticks;
    }

    fn advance(&mut self, frames: f32) {
        self.progress = (self.progress + frames * self.rate).min(1.0);
        // Rounding: a hop seen at its start lands on the same tick as the simulation's.
        if self.progress > 1.0 - 1e-4 {
            self.progress = 1.0;
        }
    }

    pub fn pos(&self) -> V2 {
        self.to + self.from_offset * (1.0 - self.progress)
    }

    // Which way a hop that started being drawn this tick turns the player (x_flip: true facing left), if it does:
    // see facing. Only as it starts, so a press the other way mid-hop (update_inputs) isn't turned back.
    pub fn facing(&self) -> Option<bool> {
        if !self.started || !self.turns {
            return None;
        }
        facing(-self.from_offset.x)
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests;
