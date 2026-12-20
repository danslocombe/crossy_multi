// The flies minigame (docs/flies.md): toads in a walled arena catch flies with their tongues. Flies wander between
// neighbouring tiles; a few are about at once, appearing away from the toads; the most caught when the time's up
// wins, and a tie is settled by a golden fly in the middle that only the tied can catch. Entered from the lobby by
// the console's `flies` (start); back to the lobby at the end.
//
// A toad's tongue (tongue_tiles) points the way they face, up to TONGUE_REACH tiles, stopping at walls and toads:
//   - Flick: a hop that turns them flicks it out, then it pulls back in.
//   - Stand: it grows while they stand still, and goes back in when they move.
// With tongue_blocks, tongues are obstacles to other toads (they can't hop or be pushed onto them).
//
// Everything here is game state, stepped by the rules (crossy_ruleset.rs) and players' steps (player.rs), so it's
// deterministic and rolls back like the rest.

use froggy_rand::FroggyRand;
use serde::{Deserialize, Serialize};

use crate::crossy_ruleset::CrossyRulesetFST;
use crate::events::Event;
use crate::game::{CoordPos, Input, PlayerId, Pos, TICKS_PER_SECOND};
use crate::map::{Map, ARENA_ROUND_ID};
use crate::player::{MinigamePlayer, MoveState, PlayState, PlayerState};
use crate::player_id_map::PlayerIdMap;

// How long the game lasts, after a 3, 2, 1 countdown; how long the results show.
pub const GAME_TICKS : u32 = 45 * TICKS_PER_SECOND;
pub const COUNTDOWN_TICKS : u32 = 3 * TICKS_PER_SECOND;
pub const END_TICKS : u32 = 4 * TICKS_PER_SECOND;

// Flies about at once (the golden fly's extra), tiles tried a tick for a new one, and how far (in steps) a new one
// must be from every toad.
pub const MAX_FLIES : usize = 4;
pub const FLY_COUNT : usize = 3;
pub const SPAWN_TRIES : u32 = 8;
pub const SPAWN_MIN_DISTANCE : i32 = 4;

// A fly's step to a neighbouring tile takes FLY_STEP_TICKS; it waits FLY_WAIT_TICKS (min, max) between steps.
pub const FLY_STEP_TICKS : u32 = 10;
pub const FLY_WAIT_TICKS : (u32, u32) = (30, 90);

// The tongue: how far it reaches, how a flick goes (out, held, back in), and how fast it grows standing still.
pub const TONGUE_REACH : i32 = 3;
pub const FLICK_OUT_TICKS : u32 = 6;
pub const FLICK_HOLD_TICKS : u32 = 4;
pub const FLICK_BACK_TICKS : u32 = 6;
pub const STAND_TICKS_PER_TILE : u32 = 15;

// Where toads start (by bucket), and the golden fly's tile.
const START_TILES : [(i32, i32); 8] = [(2, 2), (17, 17), (17, 2), (2, 17), (9, 2), (10, 17), (2, 9), (17, 10)];
const GOLDEN_TILE : (i32, i32) = (9, 9);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum TongueMode {
    Flick,
    Stand,
}

// How this game of flies plays (the console's flies arguments): for playtesting.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct FliesRules {
    pub tongue : TongueMode,
    pub tongue_blocks : bool,
}

// A player's part in a game of flies (PlayerState::minigame).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct FliesPlayer {
    // Flick: the frame their tongue last flicked out.
    pub flick : Option<u32>,
    // Stand: the frame they last came to a stop.
    pub still_since : u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Fly {
    // Stepping from pos to `to`, started at step_start (pos == to: sitting still).
    pub pos : CoordPos,
    pub to : CoordPos,
    pub step_start : u32,
    pub next_step : u32,
    pub golden : bool,
}

impl Fly {
    // The tile it's on at frame: where it's stepping to once it's halfway there.
    pub fn tile(&self, frame : u32) -> CoordPos {
        if frame.saturating_sub(self.step_start) * 2 >= FLY_STEP_TICKS {
            self.to
        }
        else {
            self.pos
        }
    }

    // How far along its step it is at frame, 0 to 1 (for drawing).
    pub fn step_t(&self, frame : u32) -> f32 {
        (frame.saturating_sub(self.step_start) as f32 / FLY_STEP_TICKS as f32).min(1.0)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FliesWarmupState {
    pub rules : FliesRules,
    pub remaining_ticks : u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FliesState {
    pub rules : FliesRules,
    pub remaining_ticks : u32,
    pub flies : [Option<Fly>; MAX_FLIES],
    // Sudden death: the time's up with these many caught by more than one; only they can catch the golden fly.
    pub golden_score : Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FliesEndState {
    pub remaining_ticks : u32,
    pub winner : Option<PlayerId>,
}

// From the lobby: every player in the arena on a starting tile, in the minigame with no flies caught, and the
// countdown.
pub fn start(player_states : &mut PlayerIdMap<PlayerState>, rules : FliesRules) -> CrossyRulesetFST {
    for id in player_states.valid_ids() {
        let bucket = player_states.bucket_of(id).unwrap();
        let (x, y) = START_TILES[bucket % START_TILES.len()];
        let player = player_states.get_mut(id).unwrap();
        player.reset_to_pos(Pos::new_coord(x, y));
        player.play = PlayState::Playing;
        player.score = 0;
        player.facing = Input::Up;
        player.minigame = MinigamePlayer::Flies(FliesPlayer { flick : None, still_since : 0 });
    }
    CrossyRulesetFST::FliesWarmup(FliesWarmupState { rules, remaining_ticks : COUNTDOWN_TICKS })
}

pub fn tick_warmup(frame_id : u32, state : &FliesWarmupState, player_states : &mut PlayerIdMap<PlayerState>, events : &mut Vec<Event>) -> CrossyRulesetFST {
    if player_states.count_populated() == 0 {
        return back_to_lobby(player_states, events);
    }

    match state.remaining_ticks.checked_sub(1) {
        Some(remaining_ticks) => {
            let seconds_left = remaining_ticks / TICKS_PER_SECOND;
            if seconds_left != state.remaining_ticks / TICKS_PER_SECOND {
                events.push(Event::Countdown { round_id : ARENA_ROUND_ID, seconds_left : seconds_left as u8 });
            }
            CrossyRulesetFST::FliesWarmup(FliesWarmupState { rules : state.rules, remaining_ticks })
        }
        None => {
            // Standing tongues start growing now.
            for id in player_states.valid_ids() {
                if let MinigamePlayer::Flies(flies_player) = &mut player_states.get_mut(id).unwrap().minigame {
                    flies_player.still_since = frame_id;
                }
            }
            events.push(Event::RoundStarted { round_id : ARENA_ROUND_ID });
            CrossyRulesetFST::Flies(FliesState {
                rules : state.rules,
                remaining_ticks : GAME_TICKS,
                flies : [None; MAX_FLIES],
                golden_score : None,
            })
        }
    }
}

// A tick of the game, after the players have stepped: catches, the flies' steps, new flies, then the clock.
pub fn tick(frame_id : u32, state : &FliesState, player_states : &mut PlayerIdMap<PlayerState>, map : &Map, events : &mut Vec<Event>) -> CrossyRulesetFST {
    if player_states.count_populated() == 0 {
        return back_to_lobby(player_states, events);
    }

    let mut state = state.clone();

    // Catches, in bucket order (the first to reach a fly has it).
    for id in player_states.valid_ids() {
        let player = *player_states.get(id).unwrap();
        if player.play != PlayState::Playing {
            continue;
        }
        let (tiles, count) = reach(&player, frame_id, &state.rules, player_states, map);
        for slot in 0..MAX_FLIES {
            let Some(fly) = state.flies[slot] else {
                continue;
            };
            let tile = fly.tile(frame_id);
            let mut caught = false;
            for i in 0..count {
                if tiles[i] == tile {
                    caught = true;
                }
            }
            if !caught {
                continue;
            }
            if fly.golden {
                // Only the tied can catch it, and whoever does wins.
                if Some(player.score) != state.golden_score {
                    continue;
                }
                player_states.get_mut(id).unwrap().score += 1;
                events.push(Event::FlyCaught { player : id, pos : tile, golden : true });
                return end(Some(id), events);
            }
            state.flies[slot] = None;
            player_states.get_mut(id).unwrap().score += 1;
            events.push(Event::FlyCaught { player : id, pos : tile, golden : false });
        }
    }

    step_flies(frame_id, &mut state, player_states, map);

    if state.golden_score.is_none() {
        spawn_flies(frame_id, &mut state, player_states, map);

        match state.remaining_ticks.checked_sub(1) {
            Some(remaining_ticks) => state.remaining_ticks = remaining_ticks,
            None => {
                // Time's up: the most caught wins; a tie goes to the golden fly.
                let mut best = 0;
                let mut leader = None;
                let mut leaders = 0;
                for (id, player) in player_states.iter() {
                    if player.play != PlayState::Playing {
                        continue;
                    }
                    if leader.is_none() || player.score > best {
                        best = player.score;
                        leader = Some(id);
                        leaders = 1;
                    }
                    else if player.score == best {
                        leaders += 1;
                    }
                }
                if leaders <= 1 {
                    return end(leader, events);
                }
                state.golden_score = Some(best);
                state.flies = [None; MAX_FLIES];
                let golden = CoordPos::new(GOLDEN_TILE.0, GOLDEN_TILE.1);
                state.flies[0] = Some(Fly { pos : golden, to : golden, step_start : frame_id, next_step : u32::MAX, golden : true });
                events.push(Event::GoldenFly { score : best });
            }
        }
    }

    CrossyRulesetFST::Flies(state)
}

pub fn tick_end(state : &FliesEndState, player_states : &mut PlayerIdMap<PlayerState>, events : &mut Vec<Event>) -> CrossyRulesetFST {
    match state.remaining_ticks.checked_sub(1) {
        Some(remaining_ticks) => CrossyRulesetFST::FliesEnd(FliesEndState { remaining_ticks, winner : state.winner }),
        None => back_to_lobby(player_states, events),
    }
}

fn end(winner : Option<PlayerId>, events : &mut Vec<Event>) -> CrossyRulesetFST {
    events.push(Event::RoundEnded { round_id : ARENA_ROUND_ID, winner });
    CrossyRulesetFST::FliesEnd(FliesEndState { remaining_ticks : END_TICKS, winner })
}

fn back_to_lobby(player_states : &mut PlayerIdMap<PlayerState>, events : &mut Vec<Event>) -> CrossyRulesetFST {
    for id in player_states.valid_ids() {
        let player = player_states.get_mut(id).unwrap();
        player.score = 0;
        player.minigame = MinigamePlayer::None;
    }
    events.push(Event::BackToLobby);
    crate::crossy_ruleset::back_to_lobby(player_states)
}

// Each fly due a step takes one to a random free neighbouring tile (none free: it waits).
fn step_flies(frame_id : u32, state : &mut FliesState, player_states : &PlayerIdMap<PlayerState>, map : &Map) {
    for slot in 0..MAX_FLIES {
        let Some(mut fly) = state.flies[slot] else {
            continue;
        };
        if fly.golden || frame_id < fly.next_step {
            continue;
        }

        let rand = FroggyRand::from_hash((frame_id, slot, "fly"));
        fly.pos = fly.to;
        let dirs = [Input::Up, Input::Down, Input::Left, Input::Right];
        let first = rand.gen_usize_range("dir", 0, 3);
        for i in 0..dirs.len() {
            let to = fly.pos.apply_input(dirs[(first + i) % dirs.len()]);
            if tile_free_for_fly(to, slot, state, player_states, map, frame_id) {
                fly.to = to;
                fly.step_start = frame_id;
                break;
            }
        }
        fly.next_step = frame_id + FLY_STEP_TICKS + rand.gen_usize_range("wait", FLY_WAIT_TICKS.0 as usize, FLY_WAIT_TICKS.1 as usize) as u32;
        state.flies[slot] = Some(fly);
    }
}

// While there are fewer than FLY_COUNT, SPAWN_TRIES random tiles a tick for a new one: the first free one at least
// SPAWN_MIN_DISTANCE from every toad.
fn spawn_flies(frame_id : u32, state : &mut FliesState, player_states : &PlayerIdMap<PlayerState>, map : &Map) {
    let mut count = 0;
    let mut free_slot = None;
    for slot in 0..MAX_FLIES {
        match state.flies[slot] {
            Some(_) => count += 1,
            None => {
                if free_slot.is_none() {
                    free_slot = Some(slot);
                }
            }
        }
    }
    let Some(slot) = free_slot else {
        return;
    };
    if count >= FLY_COUNT {
        return;
    }

    let rand = FroggyRand::from_hash((frame_id, "fly_spawn"));
    for attempt in 0..SPAWN_TRIES {
        let tile = CoordPos::new(
            rand.gen_usize_range(("x", attempt), 1, 18) as i32,
            rand.gen_usize_range(("y", attempt), 1, 18) as i32);
        if !tile_free_for_fly(tile, slot, state, player_states, map, frame_id) {
            continue;
        }
        let mut far = true;
        for (_, player) in player_states.iter() {
            if player.play != PlayState::Playing {
                continue;
            }
            if let Pos::Coord(pos) = body_tile(player) {
                if (pos.x - tile.x).abs() + (pos.y - tile.y).abs() < SPAWN_MIN_DISTANCE {
                    far = false;
                }
            }
        }
        if !far {
            continue;
        }
        let wait = rand.gen_usize_range(("wait", attempt), FLY_WAIT_TICKS.0 as usize, FLY_WAIT_TICKS.1 as usize) as u32;
        state.flies[slot] = Some(Fly { pos : tile, to : tile, step_start : frame_id, next_step : frame_id + wait, golden : false });
        return;
    }
}

// Not a wall, no toad there (standing or hopping to it), and no other fly (sitting or stepping to it).
fn tile_free_for_fly(tile : CoordPos, slot : usize, state : &FliesState, player_states : &PlayerIdMap<PlayerState>, map : &Map, frame_id : u32) -> bool {
    if map.arena_blocked(tile) {
        return false;
    }
    for (_, player) in player_states.iter() {
        if player.play != PlayState::Playing {
            continue;
        }
        if player.pos == Pos::Coord(tile) {
            return false;
        }
        if let MoveState::Moving(moving) = &player.move_state {
            if moving.target == Pos::Coord(tile) {
                return false;
            }
        }
    }
    for other in 0..MAX_FLIES {
        if other == slot {
            continue;
        }
        if let Some(fly) = state.flies[other] {
            if fly.pos == tile || fly.to == tile || fly.tile(frame_id) == tile {
                return false;
            }
        }
    }
    true
}

// Where a toad's body is for catching and tongues: where they're hopping to (they're on their way), or where they
// stand.
pub fn body_tile(player : &PlayerState) -> Pos {
    if let MoveState::Moving(moving) = &player.move_state {
        return moving.target;
    }
    player.pos
}

// How far the tongue would reach this frame, before walls and toads stop it.
pub fn tongue_length(player : &PlayerState, rules : &FliesRules, frame_id : u32) -> i32 {
    let MinigamePlayer::Flies(flies_player) = &player.minigame else {
        return 0;
    };
    match rules.tongue {
        TongueMode::Flick => {
            let Some(start) = flies_player.flick else {
                return 0;
            };
            let t = frame_id.saturating_sub(start);
            if t < FLICK_OUT_TICKS {
                // Out over FLICK_OUT_TICKS: a tile at once, all of it by the end.
                1 + (t * (TONGUE_REACH as u32 - 1) / FLICK_OUT_TICKS.max(1)) as i32
            }
            else if t < FLICK_OUT_TICKS + FLICK_HOLD_TICKS {
                TONGUE_REACH
            }
            else if t < FLICK_OUT_TICKS + FLICK_HOLD_TICKS + FLICK_BACK_TICKS {
                let back = t - FLICK_OUT_TICKS - FLICK_HOLD_TICKS;
                TONGUE_REACH - (back * TONGUE_REACH as u32 / FLICK_BACK_TICKS) as i32
            }
            else {
                0
            }
        }
        TongueMode::Stand => {
            if player.move_state != MoveState::Stationary {
                return 0;
            }
            ((frame_id.saturating_sub(flies_player.still_since) / STAND_TICKS_PER_TILE) as i32).min(TONGUE_REACH)
        }
    }
}

// The tiles a player's tongue covers at frame_id, out from their body the way they face, stopping at walls and other
// toads: up to TONGUE_REACH, how many in the count.
pub fn tongue_tiles(player : &PlayerState, frame_id : u32, rules : &FliesRules, player_states : &PlayerIdMap<PlayerState>, map : &Map) -> ([CoordPos; TONGUE_REACH as usize], usize) {
    let mut tiles = [CoordPos::new(0, 0); TONGUE_REACH as usize];
    let mut count = 0;
    let Pos::Coord(origin) = body_tile(player) else {
        return (tiles, 0);
    };
    let length = tongue_length(player, rules, frame_id);
    let mut tile = origin;
    for _ in 0..length {
        tile = tile.apply_input(player.facing);
        if map.arena_blocked(tile) || body_on(tile, player.id, player_states) {
            break;
        }
        tiles[count] = tile;
        count += 1;
    }
    (tiles, count)
}

// The tiles a player catches flies on at frame_id: their body's and their tongue's.
pub fn reach(player : &PlayerState, frame_id : u32, rules : &FliesRules, player_states : &PlayerIdMap<PlayerState>, map : &Map) -> ([CoordPos; TONGUE_REACH as usize + 1], usize) {
    let mut tiles = [CoordPos::new(0, 0); TONGUE_REACH as usize + 1];
    let mut count = 0;
    if let Pos::Coord(body) = body_tile(player) {
        tiles[0] = body;
        count = 1;
    }
    let (tongue, tongue_count) = tongue_tiles(player, frame_id, rules, player_states, map);
    for i in 0..tongue_count {
        tiles[count] = tongue[i];
        count += 1;
    }
    (tiles, count)
}

// Whether another toad playing is at tile (standing or hopping to it).
fn body_on(tile : CoordPos, ignore : PlayerId, player_states : &PlayerIdMap<PlayerState>) -> bool {
    for (id, other) in player_states.iter() {
        if id == ignore || other.play != PlayState::Playing {
            continue;
        }
        if other.pos == Pos::Coord(tile) || body_tile(other) == Pos::Coord(tile) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests;
