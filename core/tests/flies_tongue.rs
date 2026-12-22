// The flies tongue with tuned values: it only starts growing once it has a target in reach, waits a delay first,
// speeds up as it goes (an exponent below 1), and goes back in at full reach, once a stop. Its own test binary, since
// FliesConfig is global and the unit tests (in parallel, in theirs) use the defaults.

use std::mem::MaybeUninit;

use crossy_multi_core::crossy_ruleset::{CrossyRulesetFST, GameConfig};
use crossy_multi_core::flies::{self, FliesConfig, FliesPlayerState, Fly, COUNTDOWN_TICKS, MAX_FLIES};
use crossy_multi_core::game::{CoordPos, GameState, Input};
use crossy_multi_core::map::arena;
use crossy_multi_core::map::Map;
use crossy_multi_core::player::{MinigameState, MoveState};
use crossy_multi_core::sim::Sim;
use crossy_multi_core::{PlayerId, PlayerInputs, Pos};

// Standing still with a target in reach, tiles at 5 (the delay) + round(8 * sqrt(n)) ticks: 13, 16, 19, 21, 23.
// Reach 2 with no flies eaten, so full reach at 16, and back in 5 ticks later at 21.
fn tuned() -> FliesConfig {
    let mut cfg = FliesConfig::default();
    cfg.tongue_delay_ticks = 5;
    cfg.tongue_step_ticks = 8;
    cfg.tongue_step_exponent = 0.5;
    cfg.tongue_retract_at_max = true;
    cfg.tongue_hold_ticks = 5;
    cfg.tongue_out_on_landing = false;
    cfg
}

// The arena it plays in (arenas/test.txt; not ARENA_LAYOUT, which gets redrawn): the room x 5 to 14, y 4 to 15.
const TEST_ARENA : &str = include_str!("arenas/test.txt");

fn init_config() {
    static INIT : std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| unsafe {
        flies::g_flies_config = MaybeUninit::new(tuned());
    });
}

// One toad in a game of flies, standing on (5, 14) facing up (the wall's eleven tiles off), stopped now; no
// flies about (three parked in the corners, so no new ones).
fn flies_sim() -> Sim {
    init_config();
    let mut state = GameState::new(GameConfig::default());
    state = state.add_player(PlayerId(0), Pos::new_coord(5, 8));
    let mut map = Map::new("flies_test");
    map.set_arena_layout(arena::read_text(TEST_ARENA).unwrap());
    let mut sim = Sim::new(state, map);
    sim.state.rules_state.fst = flies::start(&mut sim.state.player_states, &sim.map);
    let state = sim.state.clone();
    sim.set_state(&state);
    for _ in 0..COUNTDOWN_TICKS + 1 {
        sim.tick(PlayerInputs::default());
    }

    let frame = sim.state.frame_id;
    let CrossyRulesetFST::Flies(flies_state) = &mut sim.state.rules_state.fst else {
        panic!("{:?}", sim.state.rules_state.fst);
    };
    flies_state.flies = [None; MAX_FLIES];
    let parked = [(14, 5), (4, 15), (14, 15)];
    for slot in 0..parked.len() {
        let tile = CoordPos::new(parked[slot].0, parked[slot].1);
        flies_state.flies[slot] = Some(Fly { pos : tile, to : tile, step_start : frame, next_step : u32::MAX });
    }
    let player = sim.state.get_player_mut(PlayerId(0)).unwrap();
    player.reset_to_pos(Pos::new_coord(5, 14));
    player.facing = Input::Up;
    player.minigame = MinigameState::Flies(FliesPlayerState { tongue_start : None, tongue_land_frame : u32::MAX, tongue_spent : false, retract : None, yank : None });
    let state = sim.state.clone();
    sim.set_state(&state);
    sim
}

fn tongue_of(sim : &Sim) -> Vec<CoordPos> {
    let CrossyRulesetFST::Flies(flies_state) = &sim.state.rules_state.fst else {
        panic!("not in a game of flies: {:?}", sim.state.rules_state.fst);
    };
    let player = sim.state.get_player(PlayerId(0)).unwrap();
    let tongue = flies::tongue(player, sim.state.frame_id, flies_state, &sim.state.player_states, &sim.map);
    tongue.tiles[..tongue.count].to_vec()
}

#[test]
fn tile_times_are_steps_speeding_up_after_the_delay() {
    init_config();
    let mut times = Vec::new();
    for n in 1..=5 {
        times.push(flies::tongue_tile_ticks(n));
    }
    assert_eq!(times, vec![8, 11, 14, 16, 18]);
    // Stopping at frame 100: from 105.
    assert_eq!(flies::tongue_start_frame(100, false), 105);
}

#[test]
fn the_tongue_waits_for_a_target_then_goes_out_faster_and_faster_and_back_in_at_full_reach_once_a_stop() {
    let mut sim = flies_sim();
    // Nothing in line: no tongue however long they stand.
    for _ in 0..30 {
        sim.tick(PlayerInputs::default());
        assert!(tongue_of(&sim).is_empty());
    }

    // A fly two tiles up: acquired on the first tick, then the delay is 5, then a tile at 13 and two at 16 ticks
    // after acquiring; eaten at tick 17 (the acquisition tick plus 16) and the tongue's back in. It stays in till
    // they move (retract_at_max).
    let CrossyRulesetFST::Flies(flies_state) = &mut sim.state.rules_state.fst else {
        panic!("{:?}", sim.state.rules_state.fst);
    };
    flies_state.flies[0] = Some(Fly { pos : CoordPos::new(5, 12), to : CoordPos::new(5, 12), step_start : sim.state.frame_id, next_step : u32::MAX });
    let mut lengths = Vec::new();
    let mut eaten_at = None;
    for tick in 1..=30u32 {
        sim.tick(PlayerInputs::default());
        lengths.push(tongue_of(&sim).len());
        if sim.state.get_player(PlayerId(0)).unwrap().score > 0 && eaten_at.is_none() {
            eaten_at = Some(tick);
        }
    }
    let mut expected = Vec::new();
    for tick in 1..=30u32 {
        let length = if tick >= 17 { 0 } else if tick >= 14 { 1 } else { 0 };
        expected.push(length);
    }
    assert_eq!(lengths, expected);
    assert_eq!(eaten_at, Some(17));

    // Hopping right arms it again; no target right: stays in.
    let mut inputs = PlayerInputs::default();
    inputs.set(PlayerId(0), Input::Right);
    sim.tick(inputs);
    while sim.state.get_player(PlayerId(0)).unwrap().move_state != MoveState::Stationary {
        assert!(tongue_of(&sim).is_empty());
        sim.tick(PlayerInputs::default());
    }
    for _ in 0..30 {
        sim.tick(PlayerInputs::default());
        assert!(tongue_of(&sim).is_empty());
    }
}
