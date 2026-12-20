use super::*;
use crate::crossy_ruleset::GameConfig;
use crate::game::{GameState, PlayerInputs};
use crate::sim::Sim;

const FLICK : FliesRules = FliesRules { tongue : TongueMode::Flick, tongue_blocks : false };
const STAND : FliesRules = FliesRules { tongue : TongueMode::Stand, tongue_blocks : false };

// A game of flies with `players` toads (ids 0.., on START_TILES by bucket), at the end of its countdown: the next
// tick starts it.
fn flies_sim(players : u8, rules : FliesRules) -> Sim {
    let mut state = GameState::new(GameConfig::default());
    for i in 0..players {
        state = state.add_player(PlayerId(i), Pos::new_coord(5 + i as i32 * 2, 8));
    }
    let mut sim = Sim::new(state, Map::new("flies_test"));
    sim.state.rules_state.fst = start(&mut sim.state.player_states, rules);
    let state = sim.state.clone();
    sim.set_state(&state);
    for _ in 0..COUNTDOWN_TICKS + 1 {
        sim.tick(PlayerInputs::default());
    }
    assert!(matches!(sim.state.rules_state.fst, CrossyRulesetFST::Flies(_)), "{:?}", sim.state.rules_state.fst);
    sim
}

fn press(id : u8, input : Input) -> PlayerInputs {
    let mut inputs = PlayerInputs::default();
    inputs.set(PlayerId(id), input);
    inputs
}

// Ticks until the player's standing still and can move again.
fn settle(sim : &mut Sim) {
    for _ in 0..20 {
        sim.tick(PlayerInputs::default());
    }
}

fn flies_state(sim : &Sim) -> &FliesState {
    match &sim.state.rules_state.fst {
        CrossyRulesetFST::Flies(state) => state,
        other => panic!("not in a game of flies: {:?}", other),
    }
}

fn flies_state_mut(sim : &mut Sim) -> &mut FliesState {
    match &mut sim.state.rules_state.fst {
        CrossyRulesetFST::Flies(state) => state,
        other => panic!("not in a game of flies: {:?}", other),
    }
}

fn tile_of(sim : &Sim, id : u8) -> CoordPos {
    match sim.state.get_player(PlayerId(id)).unwrap().pos {
        Pos::Coord(pos) => pos,
        other => panic!("not on a tile: {:?}", other),
    }
}

fn tongue_of(sim : &Sim, id : u8) -> Vec<CoordPos> {
    let rules = flies_state(sim).rules;
    let player = sim.state.get_player(PlayerId(id)).unwrap();
    let (tiles, count) = tongue_tiles(player, sim.state.frame_id, &rules, &sim.state.player_states, &sim.map);
    tiles[..count].to_vec()
}

// A still fly on tile, in the first free slot (no new ones from spawning while FLY_COUNT are about).
fn put_fly(sim : &mut Sim, tile : CoordPos) {
    let frame = sim.state.frame_id;
    let state = flies_state_mut(sim);
    for slot in 0..MAX_FLIES {
        if state.flies[slot].is_none() {
            state.flies[slot] = Some(Fly { pos : tile, to : tile, step_start : frame, next_step : u32::MAX, golden : false });
            return;
        }
    }
    panic!("no room for a fly");
}

fn fly_count(state : &FliesState) -> usize {
    let mut count = 0;
    for slot in 0..MAX_FLIES {
        if state.flies[slot].is_some() {
            count += 1;
        }
    }
    count
}

fn clear_flies(sim : &mut Sim) {
    flies_state_mut(sim).flies = [None; MAX_FLIES];
}

#[test]
fn the_arena_is_walled_with_four_blocks_inside() {
    let mut map = Map::new("flies_test");
    map.generate_ahead(ARENA_ROUND_ID, 0);
    for i in 0..20 {
        assert!(map.arena_blocked(CoordPos::new(i, 0)), "top wall at {}", i);
        assert!(map.arena_blocked(CoordPos::new(i, 19)), "bottom wall at {}", i);
        assert!(map.arena_blocked(CoordPos::new(0, i)), "left wall at {}", i);
        assert!(map.arena_blocked(CoordPos::new(19, i)), "right wall at {}", i);
    }
    assert!(map.arena_blocked(CoordPos::new(5, 5)));
    assert!(map.arena_blocked(CoordPos::new(14, 14)));
    assert!(!map.arena_blocked(CoordPos::new(9, 9)));
    for (x, y) in START_TILES {
        assert!(!map.arena_blocked(CoordPos::new(x, y)), "start tile {:?}", (x, y));
    }
}

#[test]
fn toads_start_on_their_tiles_and_wait_out_the_countdown() {
    let mut state = GameState::new(GameConfig::default());
    for i in 0..3 {
        state = state.add_player(PlayerId(i), Pos::new_coord(5 + i as i32 * 2, 8));
    }
    let mut sim = Sim::new(state, Map::new("flies_test"));
    sim.state.rules_state.fst = start(&mut sim.state.player_states, FLICK);
    let state = sim.state.clone();
    sim.set_state(&state);
    for i in 0..3u8 {
        assert_eq!(tile_of(&sim, i), CoordPos::new(START_TILES[i as usize].0, START_TILES[i as usize].1));
    }

    // Pressing in the countdown does nothing.
    sim.tick(press(0, Input::Down));
    settle(&mut sim);
    assert_eq!(tile_of(&sim, 0), CoordPos::new(START_TILES[0].0, START_TILES[0].1));
    assert!(matches!(sim.state.rules_state.fst, CrossyRulesetFST::FliesWarmup(_)));
}

#[test]
fn flies_appear_away_from_the_toads_and_wander_a_tile_at_a_time() {
    let mut sim = flies_sim(4, FLICK);
    let mut last : [Option<CoordPos>; MAX_FLIES] = [None; MAX_FLIES];
    for _ in 0..600 {
        let before = flies_state(&sim).flies;
        sim.tick(PlayerInputs::default());
        let state = flies_state(&sim);
        let mut count = 0;
        for slot in 0..MAX_FLIES {
            let Some(fly) = state.flies[slot] else {
                last[slot] = None;
                continue;
            };
            count += 1;
            assert!(!fly.golden);
            assert!(!sim.map.arena_blocked(fly.to), "{:?}", fly);
            let manhattan = (fly.to.x - fly.pos.x).abs() + (fly.to.y - fly.pos.y).abs();
            assert!(manhattan <= 1, "a step is to a neighbour: {:?}", fly);
            if before[slot].is_none() {
                // Just appeared: far enough from every toad.
                for (_, player) in sim.state.player_states.iter() {
                    let Pos::Coord(pos) = player.pos else { continue; };
                    assert!((pos.x - fly.to.x).abs() + (pos.y - fly.to.y).abs() >= SPAWN_MIN_DISTANCE);
                }
            }
            last[slot] = Some(fly.to);
        }
        assert!(count <= FLY_COUNT);
    }
    assert_eq!(fly_count(flies_state(&sim)), FLY_COUNT);
}

#[test]
fn a_hop_that_turns_flicks_the_tongue_out_and_back() {
    let mut sim = flies_sim(1, FLICK);
    clear_flies(&mut sim);
    // From (2, 2) facing up: hopping down turns, so the tongue flicks down from the tile hopped to.
    sim.tick(press(0, Input::Down));
    let frame = sim.state.frame_id;
    let mut longest = 0;
    for _ in 0..FLICK_OUT_TICKS + FLICK_HOLD_TICKS + FLICK_BACK_TICKS + 2 {
        let tongue = tongue_of(&sim, 0);
        longest = longest.max(tongue.len());
        for (i, tile) in tongue.iter().enumerate() {
            assert_eq!(*tile, CoordPos::new(2, 3 + 1 + i as i32));
        }
        sim.tick(PlayerInputs::default());
    }
    assert_eq!(longest, TONGUE_REACH as usize);
    assert!(tongue_of(&sim, 0).is_empty(), "back in by frame {}", frame + 20);

    // Hopping the same way again doesn't.
    settle(&mut sim);
    sim.tick(press(0, Input::Down));
    sim.tick(PlayerInputs::default());
    assert!(tongue_of(&sim, 0).is_empty());
}

#[test]
fn the_tongue_stops_at_walls_and_toads() {
    let mut sim = flies_sim(2, FLICK);
    clear_flies(&mut sim);
    // Player 0 at (2, 2) turns left: the wall's at x 0, so one tile.
    sim.tick(press(0, Input::Left));
    for _ in 0..FLICK_OUT_TICKS + 1 {
        sim.tick(PlayerInputs::default());
    }
    // Hopped to (1, 2) facing left: the wall's straight ahead, no room for a tongue.
    assert!(tongue_of(&sim, 0).is_empty());

    // A toad in the way stops it short of them.
    settle(&mut sim);
    sim.state.get_player_mut(PlayerId(1)).unwrap().pos = Pos::new_coord(1, 5);
    let state = sim.state.clone();
    sim.set_state(&state);
    sim.tick(press(0, Input::Down));
    for _ in 0..FLICK_OUT_TICKS + 1 {
        sim.tick(PlayerInputs::default());
    }
    // Player 0 hopped from (1, 2) down to (1, 3); player 1's at (1, 5).
    assert_eq!(tongue_of(&sim, 0), vec![CoordPos::new(1, 4)]);
}

#[test]
fn standing_still_grows_the_tongue_and_moving_takes_it_in() {
    let mut sim = flies_sim(1, STAND);
    clear_flies(&mut sim);
    assert!(tongue_of(&sim, 0).is_empty());
    for _ in 0..STAND_TICKS_PER_TILE * 2 {
        sim.tick(PlayerInputs::default());
    }
    // Facing up from (2, 2): (2, 1), then the wall.
    assert_eq!(tongue_of(&sim, 0), vec![CoordPos::new(2, 1)]);

    sim.tick(press(0, Input::Down));
    assert!(tongue_of(&sim, 0).is_empty());
    settle(&mut sim);
    for _ in 0..STAND_TICKS_PER_TILE * 3 {
        sim.tick(PlayerInputs::default());
    }
    // Facing down from (2, 3) now: three tiles.
    assert_eq!(tongue_of(&sim, 0), vec![CoordPos::new(2, 4), CoordPos::new(2, 5), CoordPos::new(2, 6)]);
}

#[test]
fn the_tongue_catches_a_fly() {
    let mut sim = flies_sim(1, FLICK);
    clear_flies(&mut sim);
    put_fly(&mut sim, CoordPos::new(2, 6));
    // Flick down from (2, 3): reaches (2, 6).
    sim.tick(press(0, Input::Down));
    let mut caught = false;
    for _ in 0..FLICK_OUT_TICKS + FLICK_HOLD_TICKS {
        for event in sim.events.iter() {
            if let Event::FlyCaught { player, pos, golden } = event {
                assert_eq!((*player, *pos, *golden), (PlayerId(0), CoordPos::new(2, 6), false));
                caught = true;
            }
        }
        sim.tick(PlayerInputs::default());
    }
    assert!(caught);
    assert_eq!(sim.state.get_player(PlayerId(0)).unwrap().score, 1);
}

#[test]
fn a_tongue_blocks_other_toads_only_with_tongue_blocks() {
    for blocks in [false, true] {
        let rules = FliesRules { tongue : TongueMode::Stand, tongue_blocks : blocks };
        let mut sim = flies_sim(2, rules);
        clear_flies(&mut sim);
        // Player 0 at (2, 2) faces right; player 1 just below the tongue's second tile.
        sim.state.get_player_mut(PlayerId(0)).unwrap().facing = Input::Right;
        sim.state.get_player_mut(PlayerId(1)).unwrap().pos = Pos::new_coord(4, 3);
        let state = sim.state.clone();
        sim.set_state(&state);
        for _ in 0..STAND_TICKS_PER_TILE * 3 {
            sim.tick(PlayerInputs::default());
        }
        assert_eq!(tongue_of(&sim, 0), vec![CoordPos::new(3, 2), CoordPos::new(4, 2), CoordPos::new(5, 2)]);

        sim.tick(press(1, Input::Up));
        let moved = sim.state.get_player(PlayerId(1)).unwrap().move_state != MoveState::Stationary;
        assert_eq!(moved, !blocks, "tongue_blocks {}", blocks);
    }
}

#[test]
fn the_most_caught_wins_when_the_time_is_up() {
    let mut sim = flies_sim(2, FLICK);
    sim.state.get_player_mut(PlayerId(1)).unwrap().score = 2;
    flies_state_mut(&mut sim).remaining_ticks = 0;
    sim.tick(PlayerInputs::default());
    let CrossyRulesetFST::FliesEnd(end) = &sim.state.rules_state.fst else {
        panic!("{:?}", sim.state.rules_state.fst);
    };
    assert_eq!(end.winner, Some(PlayerId(1)));

    // Then back to the lobby, scores gone.
    for _ in 0..END_TICKS + 1 {
        sim.tick(PlayerInputs::default());
    }
    assert!(sim.state.rules_state.fst.in_lobby());
    for (_, player) in sim.state.player_states.iter() {
        assert_eq!((player.score, player.minigame), (0, MinigamePlayer::None));
    }
}

#[test]
fn a_tie_is_raced_for_with_the_golden_fly_which_only_the_tied_can_catch() {
    let mut sim = flies_sim(3, FLICK);
    sim.state.get_player_mut(PlayerId(0)).unwrap().score = 1;
    sim.state.get_player_mut(PlayerId(1)).unwrap().score = 1;
    flies_state_mut(&mut sim).remaining_ticks = 0;
    sim.tick(PlayerInputs::default());
    let state = flies_state(&sim);
    assert_eq!(state.golden_score, Some(1));
    let golden = CoordPos::new(GOLDEN_TILE.0, GOLDEN_TILE.1);
    let fly = state.flies[0].unwrap();
    assert_eq!((fly.to, fly.golden), (golden, true));
    assert_eq!(fly_count(state), 1);

    // Player 2 (not tied) turning to flick at it from below: their tongue covers it, and nothing happens.
    sim.state.get_player_mut(PlayerId(2)).unwrap().pos = Pos::new_coord(9, 11);
    sim.state.get_player_mut(PlayerId(2)).unwrap().facing = Input::Down;
    let state = sim.state.clone();
    sim.set_state(&state);
    sim.tick(press(2, Input::Up));
    let mut covered = false;
    for _ in 0..FLICK_OUT_TICKS + FLICK_HOLD_TICKS {
        sim.tick(PlayerInputs::default());
        if tongue_of(&sim, 2).contains(&golden) {
            covered = true;
        }
    }
    assert!(covered);
    assert!(matches!(sim.state.rules_state.fst, CrossyRulesetFST::Flies(_)));

    // Player 0 (tied) does it: they win.
    settle(&mut sim);
    sim.state.get_player_mut(PlayerId(2)).unwrap().pos = Pos::new_coord(15, 15);
    sim.state.get_player_mut(PlayerId(0)).unwrap().pos = Pos::new_coord(9, 11);
    let state = sim.state.clone();
    sim.set_state(&state);
    sim.tick(press(0, Input::Down));
    settle(&mut sim);
    sim.tick(press(0, Input::Up));
    for _ in 0..FLICK_OUT_TICKS + FLICK_HOLD_TICKS {
        sim.tick(PlayerInputs::default());
        if matches!(sim.state.rules_state.fst, CrossyRulesetFST::FliesEnd(_)) {
            break;
        }
    }
    let CrossyRulesetFST::FliesEnd(end) = &sim.state.rules_state.fst else {
        panic!("{:?}", sim.state.rules_state.fst);
    };
    assert_eq!(end.winner, Some(PlayerId(0)));
}
