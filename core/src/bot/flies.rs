// Bots in the flies minigame (flies.rs, docs/flies.md). Much simpler than the race's search: the arena is small and
// nothing in it kills, so a breadth-first search over where the bot can stand and which way it faces does.
//
// A toad faces the way it last hopped and its tongue starts growing that way while it stands still once something's in
// reach, so the search is over (tile, facing): a hop from a tile goes to its neighbour facing that way. Walls and other
// toads (where they stand and where they're hopping to) are in the way.
//
//   - Holding the prize: it flees, a hop at a time: of staying and each open hop, the one with the least threat (other
//     toads near it and near the prize, which trails to the tile it leaves; more for a toad whose tongue line the
//     prize would be in).
//   - Otherwise it goes for the prize (another's, or loose: stepping onto it counts too) or a fly, whichever's nearer
//     (a fly by at least the bot's own greed less, and only while its tongue can grow): the nearest (tile, facing)
//     whose tongue line reaches it, past nothing in the way. Once there it stands for its tongue to grow out; with a
//     spent tongue (tongue_retract_at_max) where it stands isn't any use, so it goes to the next.
//   - Nothing to go for: a hop somewhere random, now and then.
//
// It waits its hop gap (BotParams::hop_gap) after landing before every hop, as in the race. Deterministic (its own
// random numbers, keyed by tick) and allocation free (fixed arrays on the stack).

use froggy_rand::FroggyRand;

use crate::flies::{self, FliesState, MAX_FLIES};
use crate::game::{CoordPos, GameState, Input, PlayerId, Pos};
use crate::map::Map;
use crate::player::{MinigameState, PlayState, PlayerState};
use crate::SCREEN_SIZE;

use super::Bot;

const SIDE : usize = SCREEN_SIZE as usize;
const TILES : usize = SIDE * SIDE;
const STATES : usize = TILES * 4;
const DIRS : [Input; 4] = [Input::Up, Input::Down, Input::Left, Input::Right];
const UNSEEN : u16 = u16::MAX;

// The most hops further a fly can be than the prize for a bot to go for the fly first (each bot has its own, from 0).
const MAX_GREED : usize = 4;

// The input for a bot in a game of flies, standing still and able to move.
pub fn think(bot : &Bot, state : &GameState, flies_state : &FliesState, map : &Map, player : &PlayerState, rand : &FroggyRand) -> Input {
    let Pos::Coord(here) = player.pos else {
        return Input::None;
    };

    // Its hop gap, from when it landed.
    let gap = bot.params.hop_gap.sample(rand, ("flies_hop_gap", bot.landed_frame));
    if state.frame_id < bot.landed_frame + gap.max(0) as u32 {
        return Input::None;
    }

    let mut blocked = [false; TILES];
    for y in 0..SIDE as i32 {
        for x in 0..SIDE as i32 {
            blocked[tile_index(CoordPos::new(x, y))] = map.arena_blocked(CoordPos::new(x, y));
        }
    }
    for (id, other) in state.player_states.iter() {
        if id == player.id || other.play != PlayState::Playing {
            continue;
        }
        if let Pos::Coord(pos) = other.pos {
            blocked[tile_index(pos)] = true;
        }
        if let Pos::Coord(target) = flies::body_tile(other) {
            blocked[tile_index(target)] = true;
        }
    }

    if flies_state.golden_fly.holder == Some(player.id) {
        return flee(state, flies_state, player, here, &blocked, rand);
    }

    hunt(state, flies_state, player, here, &blocked, rand)
}

// Goes for the prize or a fly: the first hop on the way to the nearest place its tongue would reach one.
fn hunt(state : &GameState, flies_state : &FliesState, player : &PlayerState, here : CoordPos, blocked : &[bool; TILES], rand : &FroggyRand) -> Input {
    let reach = flies::tongue_reach(player);
    let mut spent = false;
    if let MinigameState::Flies(flies_player) = &player.minigame {
        spent = flies_player.tongue_spent;
    }
    let can_grow = reach < flies::flies_config().max_reach;

    let mut fly_tiles = [CoordPos::new(0, 0); MAX_FLIES];
    let mut fly_count = 0;
    for slot in 0..MAX_FLIES {
        if let Some(fly) = flies_state.flies[slot] {
            fly_tiles[fly_count] = fly.to;
            fly_count += 1;
        }
    }

    let prize = flies_state.golden_fly;
    let prize_loose = prize.holder.is_none();

    // Breadth first over (tile, facing), from where it stands.
    let mut dist = [UNSEEN; STATES];
    let mut first_hop = [0u8; STATES];
    let mut queue = [0u16; STATES];
    let start = state_index(here, player.facing);
    dist[start] = 0;
    queue[0] = start as u16;
    let mut head = 0;
    let mut tail = 1;

    let mut best_prize : Option<(u16, u8)> = None;
    let mut best_fly : Option<(u16, u8)> = None;
    while head < tail {
        let index = queue[head] as usize;
        head += 1;
        let (tile, facing) = state_of(index);
        let d = dist[index];

        // Standing here with its tongue spent does nothing.
        let useless = index == start && spent;
        if !useless {
            if best_prize.is_none() {
                let on_it = prize_loose && tile == prize.pos;
                if on_it || line_reaches(tile, facing, prize.pos, reach, blocked) {
                    best_prize = Some((d, first_hop[index]));
                }
            }
            if best_fly.is_none() && can_grow {
                for i in 0..fly_count {
                    if tile == fly_tiles[i] || line_reaches(tile, facing, fly_tiles[i], reach, blocked) {
                        best_fly = Some((d, first_hop[index]));
                    }
                }
            }
        }
        if best_prize.is_some() && (best_fly.is_some() || !can_grow) {
            break;
        }

        for dir in 0..4 {
            let to = tile.apply_input(DIRS[dir]);
            if !in_bounds(to) || blocked[tile_index(to)] {
                continue;
            }
            let next = state_index(to, DIRS[dir]);
            if dist[next] != UNSEEN {
                continue;
            }
            dist[next] = d + 1;
            first_hop[next] = if index == start { dir as u8 } else { first_hop[index] };
            queue[tail] = next as u16;
            tail += 1;
        }
    }

    let greed = rand.gen_usize_range("flies_greed", 0, MAX_GREED) as u16;
    let target = match (best_prize, best_fly) {
        (Some(prize), Some(fly)) => {
            if fly.0 + greed < prize.0 { Some(fly) } else { Some(prize) }
        }
        (Some(prize), None) => Some(prize),
        (None, Some(fly)) => Some(fly),
        (None, None) => None,
    };

    match target {
        // There already: stand for the tongue.
        Some((0, _)) => Input::None,
        Some((_, hop)) => DIRS[hop as usize],
        None => wander(state, here, blocked, rand),
    }
}

// Holding the prize: of staying and each open hop, the one with the least threat (ties: staying, then the first).
fn flee(state : &GameState, flies_state : &FliesState, player : &PlayerState, here : CoordPos, blocked : &[bool; TILES], rand : &FroggyRand) -> Input {
    let mut best_input = Input::None;
    let mut best_threat = threat(state, flies_state, player.id, here, flies_state.golden_fly.pos);
    // Start from a random direction so equal hops don't always go the same way.
    let first = rand.gen_usize_range(("flies_flee", state.frame_id), 0, 3);
    for i in 0..4 {
        let dir = DIRS[(first + i) % 4];
        let to = here.apply_input(dir);
        if !in_bounds(to) || blocked[tile_index(to)] {
            continue;
        }
        // Hopping, the prize goes to the tile it leaves.
        let threat = threat(state, flies_state, player.id, to, here);
        if threat < best_threat {
            best_threat = threat;
            best_input = dir;
        }
    }
    best_input
}

// How threatened the holder would be standing on `tile` with the prize on `prize_tile`: each other toad near either
// counts (more the nearer), and more if the prize is straight along the way they face within a tile of their reach.
fn threat(state : &GameState, flies_state : &FliesState, holder : PlayerId, tile : CoordPos, prize_tile : CoordPos) -> i32 {
    let mut total = 0;
    for (id, other) in state.player_states.iter() {
        if id == holder || other.play != PlayState::Playing {
            continue;
        }
        let Pos::Coord(pos) = flies::body_tile(other) else {
            continue;
        };
        for near in [tile, prize_tile] {
            let d = (pos.x - near.x).abs() + (pos.y - near.y).abs();
            let close = (8 - d).max(0);
            total += close * close;
        }
        let reach = flies::tongue_reach(other) + 1;
        for d in 1..=reach {
            if step_tiles(pos, other.facing, d) == prize_tile {
                total += 40;
            }
        }
    }
    total
}

// Now and then a hop somewhere open.
fn wander(state : &GameState, here : CoordPos, blocked : &[bool; TILES], rand : &FroggyRand) -> Input {
    if rand.gen_unit(("flies_wander", state.frame_id)) > 0.05 {
        return Input::None;
    }
    let first = rand.gen_usize_range(("flies_wander_dir", state.frame_id), 0, 3);
    for i in 0..4 {
        let dir = DIRS[(first + i) % 4];
        let to = here.apply_input(dir);
        if in_bounds(to) && !blocked[tile_index(to)] {
            return dir;
        }
    }
    Input::None
}

// Whether a tongue out from `from` the way `facing` would reach `target` within `reach` tiles, past nothing in the way.
fn line_reaches(from : CoordPos, facing : Input, target : CoordPos, reach : i32, blocked : &[bool; TILES]) -> bool {
    let mut tile = from;
    for _ in 0..reach {
        tile = tile.apply_input(facing);
        if !in_bounds(tile) || blocked[tile_index(tile)] {
            return false;
        }
        if tile == target {
            return true;
        }
    }
    false
}

fn step_tiles(from : CoordPos, dir : Input, tiles : i32) -> CoordPos {
    let mut pos = from;
    for _ in 0..tiles {
        pos = pos.apply_input(dir);
    }
    pos
}

fn in_bounds(tile : CoordPos) -> bool {
    tile.x >= 0 && tile.y >= 0 && tile.x < SIDE as i32 && tile.y < SIDE as i32
}

fn tile_index(tile : CoordPos) -> usize {
    tile.y as usize * SIDE + tile.x as usize
}

fn dir_index(dir : Input) -> usize {
    match dir {
        Input::Up => 0,
        Input::Down => 1,
        Input::Left => 2,
        Input::Right | Input::None => 3,
    }
}

fn state_index(tile : CoordPos, facing : Input) -> usize {
    tile_index(tile) * 4 + dir_index(facing)
}

fn state_of(index : usize) -> (CoordPos, Input) {
    let tile = index / 4;
    (CoordPos::new((tile % SIDE) as i32, (tile / SIDE) as i32), DIRS[index % 4])
}
