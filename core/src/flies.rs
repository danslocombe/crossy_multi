// The flies minigame (docs/flies.md): toads in a small walled arena fight over one prize (the golden fly) with their
// tongues. Whoever holds it when the time's up wins; if nobody does, the first to take it after (overtime). Flies
// wander about, and each one eaten makes its toad's tongue a tile longer. Entered from the lobby by the console's
// `flies` (start); back to the lobby at the end.
//
// Moving is the race's (hops, pushes, blocking): only the tongue is new. It points the way the toad last hopped,
// and only starts growing while they stand still once there's something to hit in its way within its reach (a wall or
// pillar, another toad standing still, the prize or a fly); with nothing there it stays in. Once it's growing it goes
// out to as far as it reaches (base_reach and a tile for each fly eaten, to max_reach), and moving takes it back in
// before it can strike. Once it's gone back in (at full reach after a hold, or after a yank or a grab) it stays in till
// they've moved. What its tip reaches:
//   - a wall or pillar (two tiles off or more): the toad is yanked along it to the wall;
//   - another toad standing still (two tiles off or more): they're yanked to the tile in front of the toad; two toads
//     reaching each other at once are both yanked, to the middle;
//   - the prize (but their own): they take it, and it comes to the tile in front of them;
//   - a fly: it's eaten (a tile more tongue).
// Then it goes back in. A toad's body eats flies too.
//
// The prize trails its holder: as they move, it goes to the tile behind them. Another's tongue or body takes it from
// them, and not for prize_grace_ticks after it was taken. Stepping onto it takes it too, loose or held.
//
// Everything here is game state, stepped by the rules (crossy_ruleset.rs) after the players' steps (player.rs), so
// it's deterministic and rolls back like the rest (as long as everyone's FliesConfig is the same).

use std::mem::MaybeUninit;

use fields_iter::FieldsInspect;
use froggy_rand::FroggyRand;
use serde::{Deserialize, Serialize};

use crate::crossy_ruleset::CrossyRulesetFST;
use crate::events::Event;
use crate::game::{CoordPos, Input, PlayerId, Pos, TICKS_PER_SECOND};
use crate::map::{Map, ARENA_ROUND_ID};
use crate::player::{MinigameState, MoveState, MovingState, PlayState, PlayerState, PushInfo, MOVE_TICKS};
use crate::player_id_map::PlayerIdMap;

pub const MAX_FLIES : usize = 8;
pub const MAX_TONGUE : usize = 10;

pub const COUNTDOWN_TICKS : u32 = 3 * TICKS_PER_SECOND;

#[derive(Debug, FieldsInspect)]
pub struct FliesConfig {
    pub game_ticks : u32,
    // How long results show.
    pub end_ticks : u32,

    // Flies about at once, tiles tried a tick for a new one, and how far (in steps) a new one must be from every toad.
    pub fly_count : usize,
    pub spawn_tries : u32,
    pub spawn_min_distance : i32,
    // A fly's step to a neighbouring tile takes fly_step_ticks; it waits fly_wait_min_ticks to fly_wait_max_ticks
    // between steps.
    pub fly_step_ticks : u32,
    pub fly_wait_min_ticks : u32,
    pub fly_wait_max_ticks : u32,

    // The tongue: how far it reaches with no flies eaten and at most.
    pub base_reach : i32,
    pub max_reach : i32,
    // How it goes out once it has a target in reach while standing still: nothing for tongue_delay_ticks, then it
    // reaches tile n at tongue_step_ticks * n ^ tongue_step_exponent after that (1: a tile every tongue_step_ticks;
    // below 1 it speeds up as it goes out): tongue_tile_ticks. It goes out once a stop: at full reach it stays out
    // for tongue_hold_ticks, then goes back in, and once it's back in (that way, or after catching something) it stays
    // in till they've moved. A tongue acquired the moment they land starts as if from tongue_move_delay_ticks after
    // the hop's press (a hop is HOP_TICKS, 8), so it may be out some way already.
    pub tongue_delay_ticks : u32,
    pub tongue_step_ticks : u32,
    pub tongue_step_exponent : f32,
    pub tongue_hold_ticks : u32,
    pub tongue_move_delay_ticks : u32,

    // A yank's move to the end, however far.
    pub yank_ticks : u32,

    // How long a toad that's taken the prize keeps it whatever happens.
    pub prize_grace_ticks : u32,
}

impl Default for FliesConfig {
    fn default() -> Self {
        Self {
            game_ticks : 30 * TICKS_PER_SECOND,
            end_ticks : 4 * TICKS_PER_SECOND,
            fly_count : 3,
            spawn_tries : 8,
            spawn_min_distance : 3,
            fly_step_ticks : 10,
            fly_wait_min_ticks : 30,
            fly_wait_max_ticks : 90,
            base_reach : 2,
            max_reach : 5,
            tongue_delay_ticks : 0,
            tongue_step_ticks : 10,
            tongue_step_exponent : 1.0,
            tongue_hold_ticks : 10,
            tongue_move_delay_ticks : 0,
            yank_ticks : MOVE_TICKS,
            prize_grace_ticks : 30,
        }
    }
}

pub static mut g_flies_config : MaybeUninit<FliesConfig> = MaybeUninit::uninit();

pub fn flies_config() -> &'static FliesConfig {
    unsafe { g_flies_config.assume_init_ref() }
}

// A player's part in a game of flies (PlayerState::minigame).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct FliesPlayerState {
    // The frame their tongue started growing from, once it had a target in reach; None while it hasn't.
    pub tongue_start : Option<u32>,
    // The frame they last landed on (u32::MAX if never), for a target acquired on landing.
    pub tongue_land_frame : u32,
    // Their tongue's gone out and back in since they stopped, so it stays in till they've moved.
    pub tongue_spent : bool,
    // Their tongue last went back in from this far out (for drawing it reeling in: the game has it in at once).
    pub retract : Option<Retract>,
    // Being yanked (till they land).
    pub yank : Option<Yank>,
}

// A tongue going back in, as the client draws it reeling in: when, from how many tiles out, and whether it had caught a
// fly (drawn on its tip). The game has it in at once: this is only for drawing. Till they next land.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Retract {
    pub frame : u32,
    pub tiles : i32,
    pub fly : bool,
}

// A yank under way: by a wall (by None, anchor the wall's tile: they're yanked to it) or another toad (anchor their
// tile: they're yanked to them). For drawing the tongue doing it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Yank {
    pub by : Option<PlayerId>,
    pub anchor : CoordPos,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Fly {
    // Stepping from pos to `to`, started at step_start (pos == to: sitting still).
    pub pos : CoordPos,
    pub to : CoordPos,
    pub step_start : u32,
    pub next_step : u32,
}

impl Fly {
    // The tile it's on at frame: where it's stepping to once it's halfway there.
    pub fn tile(&self, frame : u32) -> CoordPos {
        if frame.saturating_sub(self.step_start) * 2 >= flies_config().fly_step_ticks {
            self.to
        }
        else {
            self.pos
        }
    }

    // How far along its step it is at frame, 0 to 1 (for drawing).
    pub fn step_t(&self, frame : u32) -> f32 {
        (frame.saturating_sub(self.step_start) as f32 / flies_config().fly_step_ticks.max(1) as f32).min(1.0)
    }
}

// The golden fly everyone's after.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct GoldenFly {
    pub holder : Option<PlayerId>,
    pub pos : CoordPos,
    pub prev_pos : CoordPos,

    pub moved_at : u32,
    // When it was last taken.
    pub taken_at : u32,
}

impl GoldenFly {
    // Whether a toad can take it at frame (with their tongue or body): it's loose, or someone else's past their grace.
    pub fn takeable_by(&self, id : PlayerId, frame : u32) -> bool {
        match self.holder {
            None => true,
            Some(holder) => holder != id && frame >= self.taken_at + flies_config().prize_grace_ticks,
        }
    }

    fn move_to(&mut self, pos : CoordPos, frame : u32) {
        self.prev_pos = self.pos;
        self.pos = pos;
        self.moved_at = frame;
    }

    // How far along its glide from prev_pos to pos it is at frame, 0 to 1 (for drawing).
    pub fn slide_t(&self, frame : u32) -> f32 {
        (frame.saturating_sub(self.moved_at) as f32 / MOVE_TICKS as f32).min(1.0)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FliesWarmupState {
    pub remaining_ticks : u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FliesState {
    pub remaining_ticks : u32,
    // The time's up with the prize loose: the first to take it wins.
    pub overtime : bool,
    pub flies : [Option<Fly>; MAX_FLIES],
    pub golden_fly : GoldenFly,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FliesEndState {
    pub remaining_ticks : u32,
    pub winner : Option<PlayerId>,
}

// From the lobby: every player in the arena on a starting tile (the map's arena's, by bucket: map/arena.rs), in the
// minigame with no flies eaten, and the countdown.
pub fn start(player_states : &mut PlayerIdMap<PlayerState>, map : &Map) -> CrossyRulesetFST {
    for id in player_states.valid_ids() {
        let bucket = player_states.bucket_of(id).unwrap();
        let layout = map.arena_layout();

        let (tile, facing) = layout.player_starts[bucket % layout.start_count];

        let player = player_states.get_mut(id).unwrap();

        player.reset_to_pos(Pos::Coord(tile));
        player.play = PlayState::Playing;
        player.score = 0;
        player.facing = facing;
        player.minigame = MinigameState::Flies(FliesPlayerState
            { tongue_start : None, tongue_land_frame : u32::MAX, tongue_spent : false, retract : None, yank : None });
    }

    CrossyRulesetFST::FliesWarmup(FliesWarmupState { remaining_ticks : COUNTDOWN_TICKS })
}

pub fn tick_warmup(frame_id : u32, state : &FliesWarmupState, player_states : &mut PlayerIdMap<PlayerState>, map : &Map, events : &mut Vec<Event>) -> CrossyRulesetFST {
    if player_states.count_populated() == 0 {
        return back_to_lobby(player_states, events);
    }

    match state.remaining_ticks.checked_sub(1) {
        Some(remaining_ticks) => {
            let seconds_left = remaining_ticks / TICKS_PER_SECOND;
            if seconds_left != state.remaining_ticks / TICKS_PER_SECOND {
                events.push(Event::Countdown { round_id : ARENA_ROUND_ID, seconds_left : seconds_left as u8 });
            }
            CrossyRulesetFST::FliesWarmup(FliesWarmupState { remaining_ticks })
        }
        None => {
            events.push(Event::RoundStarted { round_id : ARENA_ROUND_ID });
            let golden_fly_pos = map.arena_layout().golden_fly_start;
            let golden_fly = GoldenFly
            {
                holder : None,
                pos : golden_fly_pos,
                prev_pos : golden_fly_pos,
                moved_at : frame_id,
                taken_at : frame_id
            };

            CrossyRulesetFST::Flies(FliesState {
                remaining_ticks : flies_config().game_ticks,
                overtime : false,
                flies : [None; MAX_FLIES],
                golden_fly,
            })
        }
    }
}

// A tick of the game, after the players have stepped: what tongues and bodies reach (all worked out from the toads as
// they are, then acted on in bucket order), the prize following its holder, the flies, then the clock.
pub fn tick(frame_id : u32, state : &FliesState, player_states : &mut PlayerIdMap<PlayerState>, map : &Map, events : &mut Vec<Event>) -> CrossyRulesetFST {
    if player_states.count_populated() == 0 {
        return back_to_lobby(player_states, events);
    }

    let mut state = state.clone();

    // The holder's gone: it's loose where it is.
    if let Some(holder) = state.golden_fly.holder {
        let mut holding = false;
        if let Some(player) = player_states.get(holder) {
            holding = player.play == PlayState::Playing;
        }
        if !holding {
            state.golden_fly.holder = None;
        }
    }

    // Tongues that aren't growing yet start when they have a target in reach.
    let delay = flies_config().tongue_delay_ticks;
    for id in player_states.valid_ids() {
        let player = *player_states.get(id).unwrap();
        if player.play != PlayState::Playing || player.move_state != MoveState::Stationary {
            continue;
        }
        let waiting = match &player.minigame {
            MinigameState::Flies(flies_player) => flies_player.tongue_start.is_none() && !flies_player.tongue_spent,
            _ => false,
        };
        if !waiting || !tongue_has_target(&player, frame_id, &state, player_states, map) {
            continue;
        }
        let mut start = frame_id + delay;
        if let MinigameState::Flies(flies_player) = &player.minigame {
            if flies_player.tongue_land_frame == frame_id {
                start = tongue_start_frame(frame_id, true);
            }
        }
        if let MinigameState::Flies(flies_player) = &mut player_states.get_mut(id).unwrap().minigame {
            flies_player.tongue_start = Some(start);
        }
    }

    let mut tongues = Vec::with_capacity(player_states.count_populated());
    for (id, player) in player_states.iter() {
        if player.play == PlayState::Playing {
            tongues.push((id, tongue(player, frame_id, &state, player_states, map)));
        }
    }

    for i in 0..tongues.len() {
        eat_flies(frame_id, &mut state, player_states, tongues[i].0, &tongues[i].1, events);
    }

    for i in 0..tongues.len() {
        let id = tongues[i].0;
        if body_tile(player_states.get(id).unwrap()) == Pos::Coord(state.golden_fly.pos) && state.golden_fly.takeable_by(id, frame_id) {
            let pos = state.golden_fly.pos;
            take_prize(frame_id, &mut state, id, pos, events);
            if state.overtime {
                return end(Some(id), events);
            }
            break;
        }
    }

    for i in 0..tongues.len() {
        let (id, tongue) = tongues[i];
        let player = *player_states.get(id).unwrap();
        // Yanked already this tick: the tongue's gone.
        if player.move_state != MoveState::Stationary {
            continue;
        }
        let Pos::Coord(origin) = player.pos else {
            continue;
        };

        match tongue.hit {
            // Eaten (eat_flies), and the tongue's gone back in.
            TongueHit::Nothing | TongueHit::Fly => {}
            TongueHit::Prize => {
                if state.golden_fly.takeable_by(id, frame_id) {
                    take_prize(frame_id, &mut state, id, tongue.tiles[0], events);
                    retract(player_states, id, frame_id, tongue.hit_distance, false);
                    if state.overtime {
                        return end(Some(id), events);
                    }
                }
            }
            TongueHit::Wall => {
                let anchor = step_tiles(origin, player.facing, tongue.hit_distance);
                yank(frame_id, player_states, map, id, player.facing, tongue.hit_distance - 1, None, anchor, events);
            }
            TongueHit::Toad(other) => {
                let Some(other_player) = player_states.get(other).copied() else {
                    continue;
                };
                let Pos::Coord(other_origin) = other_player.pos else {
                    continue;
                };
                // Reaching each other at once: both yanked, half way each (whoever's first in bucket order does it).
                let mut mutual = false;
                let mut other_first = false;
                for j in 0..tongues.len() {
                    if tongues[j].0 == other && tongues[j].1.hit == TongueHit::Toad(id) {
                        mutual = true;
                        other_first = j < i;
                    }
                }
                if other_first {
                    continue;
                }
                if mutual {
                    let tiles = (tongue.hit_distance - 1) / 2;
                    yank(frame_id, player_states, map, id, player.facing, tiles, Some(other), other_origin, events);
                    yank(frame_id, player_states, map, other, other_player.facing, tiles, Some(id), origin, events);

                    // The yank shows the tongues pulling: no reeling in after.
                    retract(player_states, id, frame_id, 0, false);
                    retract(player_states, other, frame_id, 0, false);
                }
                else {
                    yank(frame_id, player_states, map, other, player.facing.invert(), tongue.hit_distance - 1, Some(id), origin, events);
                    retract(player_states, id, frame_id, 0, false);
                }
            }
        }
    }

    retract_full_tongues(frame_id, &state, player_states, map);
    follow_holder(frame_id, &mut state.golden_fly, player_states);
    step_flies(frame_id, &mut state, player_states, map);
    spawn_flies(frame_id, &mut state, player_states, map);

    if !state.overtime {
        match state.remaining_ticks.checked_sub(1) {
            Some(remaining_ticks) => {
                state.remaining_ticks = remaining_ticks;
                // The clock's seconds (rounded up) change.
                if remaining_ticks > 0 && remaining_ticks % TICKS_PER_SECOND == 0 {
                    events.push(Event::FliesClock { seconds_left : (remaining_ticks / TICKS_PER_SECOND) as u16 });
                }
            }
            None => {
                if let Some(holder) = state.golden_fly.holder {
                    return end(Some(holder), events);
                }
                state.overtime = true;
                events.push(Event::Overtime);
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
    CrossyRulesetFST::FliesEnd(FliesEndState { remaining_ticks : flies_config().end_ticks, winner })
}

fn back_to_lobby(player_states : &mut PlayerIdMap<PlayerState>, events : &mut Vec<Event>) -> CrossyRulesetFST {
    for id in player_states.valid_ids() {
        let player = player_states.get_mut(id).unwrap();
        player.score = 0;
        player.minigame = MinigameState::None;
    }
    events.push(Event::BackToLobby);
    crate::crossy_ruleset::back_to_lobby(player_states)
}

fn take_prize(frame_id : u32, state : &mut FliesState, id : PlayerId, to : CoordPos, events : &mut Vec<Event>) {
    events.push(Event::PrizeTaken { player : id, from : state.golden_fly.holder, pos : state.golden_fly.pos });
    state.golden_fly.holder = Some(id);
    state.golden_fly.taken_at = frame_id;
    if to != state.golden_fly.pos {
        state.golden_fly.move_to(to, frame_id);
    }
}

// As its holder moves, the prize goes to the tile behind where they're going (where they're leaving, for a hop).
fn follow_holder(frame_id : u32, golden_fly : &mut GoldenFly, player_states : &PlayerIdMap<PlayerState>) {
    let Some(holder) = golden_fly.holder else {
        return;
    };
    let Some(player) = player_states.get(holder) else {
        return;
    };
    let MoveState::Moving(moving) = &player.move_state else {
        return;
    };
    let (Pos::Coord(from), Pos::Coord(target)) = (player.pos, moving.target) else {
        return;
    };
    let behind = CoordPos::new(target.x + (from.x - target.x).signum(), target.y + (from.y - target.y).signum());
    if behind != target && behind != golden_fly.pos {
        golden_fly.move_to(behind, frame_id);
    }
}

// A toad's tongue goes back in, from `tiles` out (drawn reeling in; 0: not), with a fly on it or not: that's it till
// they've moved.
fn retract(player_states : &mut PlayerIdMap<PlayerState>, id : PlayerId, frame_id : u32, tiles : i32, fly : bool) {
    if let MinigameState::Flies(flies_player) = &mut player_states.get_mut(id).unwrap().minigame {
        flies_player.tongue_start = None;
        flies_player.retract = if tiles > 0 { Some(Retract { frame : frame_id, tiles, fly }) } else { None };
        flies_player.tongue_spent = true;
    }
}

// Yanks a toad standing still up to `tiles` the way dir, as far as it's clear (others may have moved in this tick),
// in one move of yank_ticks. by: who's yanking them (None: a wall); anchor: what the tongue's holding.
fn yank(frame_id : u32, player_states : &mut PlayerIdMap<PlayerState>, map : &Map, id : PlayerId, dir : Input, tiles : i32, by : Option<PlayerId>, anchor : CoordPos, events : &mut Vec<Event>) {
    let player = *player_states.get(id).unwrap();
    let Pos::Coord(from) = player.pos else {
        return;
    };
    if player.move_state != MoveState::Stationary {
        return;
    }

    let mut to = from;
    for _ in 0..tiles {
        let next = to.apply_input(dir);
        if map.arena_blocked(next) || body_at(next, id, player_states).is_some() {
            break;
        }
        to = next;
    }
    if to == from {
        return;
    }

    let mut push_info = PushInfo::empty_at_frame(frame_id);
    push_info.pushed_by = by;
    let mut moving = MovingState::with_push(Pos::Coord(to), push_info);
    moving.remaining_ticks = flies_config().yank_ticks;
    let player = player_states.get_mut(id).unwrap();
    player.move_state = MoveState::Moving(moving);
    if let MinigameState::Flies(flies_player) = &mut player.minigame {
        flies_player.yank = Some(Yank { by, anchor });
    }
    events.push(Event::Yanked { player : id, by, from, to });
}

// Flies on a toad's body's tile or their tongue's are eaten: a tile more tongue each. A tongue that's caught one (it
// stops there: tongue) goes back in.
fn eat_flies(frame_id : u32, state : &mut FliesState, player_states : &mut PlayerIdMap<PlayerState>, id : PlayerId, tongue : &Tongue, events : &mut Vec<Event>) {
    if tongue.hit == TongueHit::Fly {
        retract(player_states, id, frame_id, tongue.hit_distance, true);
    }
    let body = body_tile(player_states.get(id).unwrap());
    for slot in 0..MAX_FLIES {
        let Some(fly) = state.flies[slot] else {
            continue;
        };
        let tile = fly.tile(frame_id);
        let mut eaten = body == Pos::Coord(tile);
        for i in 0..tongue.count {
            if tongue.tiles[i] == tile {
                eaten = true;
            }
        }
        if !eaten {
            continue;
        }
        state.flies[slot] = None;
        player_states.get_mut(id).unwrap().score += 1;
        events.push(Event::FlyCaught { player : id, pos : tile });
    }
}

// Each fly due a step takes one to a random free neighbouring tile (none free: it waits).
fn step_flies(frame_id : u32, state : &mut FliesState, player_states : &PlayerIdMap<PlayerState>, map : &Map) {
    let cfg = flies_config();
    for slot in 0..MAX_FLIES {
        let Some(mut fly) = state.flies[slot] else {
            continue;
        };
        if frame_id < fly.next_step {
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
        fly.next_step = frame_id + cfg.fly_step_ticks + rand.gen_usize_range("wait", cfg.fly_wait_min_ticks as usize, cfg.fly_wait_max_ticks as usize) as u32;
        state.flies[slot] = Some(fly);
    }
}

// While there are fewer than fly_count, spawn_tries random tiles of the arena a tick for a new one: the first free one
// at least spawn_min_distance from every toad.
fn spawn_flies(frame_id : u32, state : &mut FliesState, player_states : &PlayerIdMap<PlayerState>, map : &Map) {
    let cfg = flies_config();
    let mut free_slot = None;
    for slot in 0..cfg.fly_count.min(MAX_FLIES) {
        if state.flies[slot].is_none() && free_slot.is_none() {
            free_slot = Some(slot);
        }
    }
    let Some(slot) = free_slot else {
        return;
    };

    let rand = FroggyRand::from_hash((frame_id, "fly_spawn"));
    let layout = map.arena_layout();
    for attempt in 0..cfg.spawn_tries {
        let tile = CoordPos::new(
            rand.gen_usize_range(("x", attempt), layout.left as usize, layout.right as usize) as i32,
            rand.gen_usize_range(("y", attempt), layout.top as usize, layout.bottom as usize) as i32);
        if !tile_free_for_fly(tile, slot, state, player_states, map, frame_id) {
            continue;
        }
        let mut far = true;
        for (_, player) in player_states.iter() {
            if player.play != PlayState::Playing {
                continue;
            }
            if let Pos::Coord(pos) = body_tile(player) {
                if (pos.x - tile.x).abs() + (pos.y - tile.y).abs() < cfg.spawn_min_distance {
                    far = false;
                }
            }
        }
        if !far {
            continue;
        }
        let wait = rand.gen_usize_range(("wait", attempt), cfg.fly_wait_min_ticks as usize, cfg.fly_wait_max_ticks as usize) as u32;
        state.flies[slot] = Some(Fly { pos : tile, to : tile, step_start : frame_id, next_step : frame_id + wait });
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
        if player.pos == Pos::Coord(tile) || body_tile(player) == Pos::Coord(tile) {
            return false;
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

// Where a toad's body is for eating and taking the prize: where they're moving to (they're on their way), or where
// they stand.
pub fn body_tile(player : &PlayerState) -> Pos {
    if let MoveState::Moving(moving) = &player.move_state {
        return moving.target;
    }
    player.pos
}

// Another toad playing at tile (standing there, or moving from or to it), but ignore's.
fn body_at(tile : CoordPos, ignore : PlayerId, player_states : &PlayerIdMap<PlayerState>) -> Option<PlayerId> {
    for (id, other) in player_states.iter() {
        if id == ignore || other.play != PlayState::Playing {
            continue;
        }
        if other.pos == Pos::Coord(tile) || body_tile(other) == Pos::Coord(tile) {
            return Some(id);
        }
    }
    None
}

fn step_tiles(from : CoordPos, dir : Input, tiles : i32) -> CoordPos {
    let mut pos = from;
    for _ in 0..tiles {
        pos = pos.apply_input(dir);
    }
    pos
}

pub fn tongue_reach(player : &PlayerState) -> i32 {
    let cfg = flies_config();
    (cfg.base_reach + player.score as i32).min(cfg.max_reach)
}

// A move, as the tongue counts it: a hop, from the press to landing.
pub const HOP_TICKS : u32 = MOVE_TICKS + 1;

// The frame a tongue acquired when they stop at frame_id starts growing from: tongue_delay_ticks after; coming to a
// stop from a move (moved), tongue_move_delay_ticks after the move started (so it may be out some way already).
pub fn tongue_start_frame(frame_id : u32, moved : bool) -> u32 {
    let cfg = flies_config();
    if moved {
        return (frame_id + cfg.tongue_move_delay_ticks).saturating_sub(HOP_TICKS);
    }
    frame_id + cfg.tongue_delay_ticks
}

// How many ticks after a tongue starts growing (FliesPlayerState::tongue_start) it reaches its nth tile:
// tongue_step_ticks * n ^ tongue_step_exponent (in whole ticks).
pub fn tongue_tile_ticks(n : i32) -> u32 {
    let cfg = flies_config();
    (cfg.tongue_step_ticks as f32 * (n as f32).powf(cfg.tongue_step_exponent)).round() as u32
}

// How many ticks a toad's tongue has been growing, if they're standing still with it growing.
fn tongue_ticks(player : &PlayerState, frame_id : u32) -> Option<u32> {
    let MinigameState::Flies(flies_player) = &player.minigame else {
        return None;
    };
    if player.move_state != MoveState::Stationary || flies_player.tongue_spent {
        return None;
    }
    let start = flies_player.tongue_start?;
    if frame_id < start {
        return None;
    }
    Some(frame_id - start)
}

// How long a toad's tongue is this frame, before anything stops it: the tiles it's reached (tongue_tile_ticks), up to
// their reach.
pub fn tongue_length(player : &PlayerState, frame_id : u32) -> i32 {
    let Some(ticks) = tongue_ticks(player, frame_id) else {
        return 0;
    };
    let reach = tongue_reach(player).min(MAX_TONGUE as i32);
    let mut length = 0;
    while length < reach && tongue_tile_ticks(length + 1) <= ticks {
        length += 1;
    }
    length
}

// How far a toad's tongue has grown at frame_id, in tiles, between whole ones (for drawing it going out smoothly; the
// game counts whole tiles, tongue_length): before walls and toads stop it, up to their reach.
pub fn tongue_progress(player : &PlayerState, frame_id : u32) -> f32 {
    let Some(ticks) = tongue_ticks(player, frame_id) else {
        return 0.0;
    };
    let length = tongue_length(player, frame_id);
    if length >= tongue_reach(player).min(MAX_TONGUE as i32) {
        return length as f32;
    }
    let from = tongue_tile_ticks(length);
    let to = tongue_tile_ticks(length + 1);
    if to <= from {
        return length as f32;
    }
    length as f32 + (ticks - from) as f32 / (to - from) as f32
}

// Tongues that have been at full reach for tongue_hold_ticks go back in (for good, till they've moved).
fn retract_full_tongues(frame_id : u32, state : &FliesState, player_states : &mut PlayerIdMap<PlayerState>, map : &Map) {
    for id in player_states.valid_ids() {
        let player = player_states.get(id).unwrap();
        if player.play != PlayState::Playing {
            continue;
        }
        let Some(ticks) = tongue_ticks(player, frame_id) else {
            continue;
        };
        if ticks >= tongue_tile_ticks(tongue_reach(player)) + flies_config().tongue_hold_ticks {
            let tiles = tongue(player, frame_id, state, player_states, map).count as i32;
            retract(player_states, id, frame_id, tiles, false);
        }
    }
}

// Whether there's something for a tongue to hit within its reach: a wall or pillar, a standing toad (two tiles off or
// more), the prize if takeable, or a fly. (A wall or toad right in front isn't one: there's no room to pull.)
fn tongue_has_target(player : &PlayerState, frame_id : u32, state : &FliesState, player_states : &PlayerIdMap<PlayerState>, map : &Map) -> bool {
    let Pos::Coord(origin) = player.pos else {
        return false;
    };
    let prize = &state.golden_fly;
    let length = tongue_reach(player).min(MAX_TONGUE as i32);
    let mut tile = origin;
    for distance in 1..=length {
        tile = tile.apply_input(player.facing);
        if map.arena_blocked(tile) {
            return distance >= 2;
        }
        if let Some(other) = body_at(tile, player.id, player_states) {
            let standing = player_states.get(other).unwrap().move_state == MoveState::Stationary;
            return distance >= 2 && standing;
        }
        if prize.pos == tile && prize.takeable_by(player.id, frame_id) {
            return true;
        }
        if fly_on(tile, state, frame_id) {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TongueHit {
    Nothing,
    Wall,
    Toad(PlayerId),
    Prize,
    Fly,
}

#[derive(Debug, Clone, Copy)]
pub struct Tongue {
    pub tiles : [CoordPos; MAX_TONGUE],
    pub count : usize,

    pub hit : TongueHit,
    pub hit_distance : i32,
}

impl Tongue {
    // How many tiles out the tongue is drawn at frame: growing smoothly between tiles, or at its tip before a wall
    // or toad or on the prize/fly.
    pub fn drawn_tiles(&self, player : &PlayerState, frame_id : u32) -> f32 {
        if self.hit != TongueHit::Nothing || (self.count as i32) < tongue_length(player, frame_id) {
            self.count as f32
        }
        else {
            tongue_progress(player, frame_id)
        }
    }
}

// Get tongue at specific frame_id: how far it's grown out this frame, and what its tip has reached.
pub fn tongue(player : &PlayerState, frame_id : u32, state : &FliesState, player_states : &PlayerIdMap<PlayerState>, map : &Map) -> Tongue {
    let prize = &state.golden_fly;
    let mut tongue = Tongue {
        tiles : [CoordPos::new(0, 0); MAX_TONGUE],
        count : 0,
        hit : TongueHit::Nothing,
        hit_distance : 0,
    };
    let Pos::Coord(origin) = player.pos else {
        return tongue;
    };
    let length = tongue_length(player, frame_id).min(MAX_TONGUE as i32);
    let mut tile = origin;
    for distance in 1..=length {
        tile = tile.apply_input(player.facing);
        if map.arena_blocked(tile) {
            if distance >= 2 {
                tongue.hit = TongueHit::Wall;
                tongue.hit_distance = distance;
            }
            break;
        }
        if let Some(other) = body_at(tile, player.id, player_states) {
            let standing = player_states.get(other).unwrap().move_state == MoveState::Stationary;
            if distance >= 2 && standing {
                tongue.hit = TongueHit::Toad(other);
                tongue.hit_distance = distance;
            }
            break;
        }
        tongue.tiles[tongue.count] = tile;
        tongue.count += 1;
        if prize.pos == tile && prize.takeable_by(player.id, frame_id) {
            tongue.hit = TongueHit::Prize;
            tongue.hit_distance = distance;
            break;
        }
        if fly_on(tile, state, frame_id) {
            tongue.hit = TongueHit::Fly;
            tongue.hit_distance = distance;
            break;
        }
    }
    tongue
}

// Whether a fly's on tile at frame_id.
fn fly_on(tile : CoordPos, state : &FliesState, frame_id : u32) -> bool {
    for slot in 0..MAX_FLIES {
        if let Some(fly) = state.flies[slot] {
            if fly.tile(frame_id) == tile {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests;
