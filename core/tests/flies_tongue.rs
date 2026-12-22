// The flies tongue's timing with tuned values: a delay before it goes out, speeding up as it goes (an exponent below
// 1), and going back in at full reach, once a stop. Its own test binary, since FliesConfig is global and the unit tests (in
// parallel, in theirs) use the defaults.

use std::mem::MaybeUninit;

use crossy_multi_core::crossy_ruleset::{CrossyRulesetFST, GameConfig};
use crossy_multi_core::flies::{self, FliesConfig, FliesPlayer, Fly, MAX_FLIES};
use crossy_multi_core::game::{CoordPos, GameState, Input};
use crossy_multi_core::map::arena;
use crossy_multi_core::map::Map;
use crossy_multi_core::player::{MinigamePlayer, MoveState};
use crossy_multi_core::sim::Sim;
use crossy_multi_core::{PlayerId, PlayerInputs, Pos};

// Standing still, tiles at 5 (the delay) + round(8 * sqrt(n)) ticks: 13, 16, 19, 21, 23. Reach 2 with no flies
// eaten, so full reach at 16, and back in 5 ticks later at 21. From a move, it starts 2 ticks into the move (8 ticks
// from press to landing), so tiles at 2 + 8 = 10 and 2 + 11 = 13 ticks into it: 2 and 5 ticks after landing; back in
// 5 after that.
fn tuned() -> FliesConfig {
    let mut cfg = FliesConfig::default();
    cfg.tongue_delay_ticks = 5;
    cfg.tongue_step_ticks = 8;
    cfg.tongue_step_exponent = 0.5;
    cfg.tongue_retract_at_max = true;
    cfg.tongue_hold_ticks = 5;
    cfg.tongue_out_on_landing = true;
    cfg.tongue_move_delay_ticks = 2;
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
    for _ in 0..flies::flies_config().countdown_ticks + 1 {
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
    player.minigame = MinigamePlayer::Flies(FliesPlayer { tongue_start : flies::tongue_start_frame(frame, false), tongue_spent : false, retract : None, yank : None });
    let state = sim.state.clone();
    sim.set_state(&state);
    sim
}

fn tongue_length(sim : &Sim) -> i32 {
    let CrossyRulesetFST::Flies(flies_state) = &sim.state.rules_state.fst else {
        panic!("{:?}", sim.state.rules_state.fst);
    };
    flies::tongue_length(sim.state.get_player(PlayerId(0)).unwrap(), &flies_state.prize, sim.state.frame_id)
}

#[test]
fn tile_times_are_steps_speeding_up_after_the_delay() {
    init_config();
    let mut times = Vec::new();
    for n in 1..=5 {
        times.push(flies::tongue_tile_ticks(n));
    }
    assert_eq!(times, vec![8, 11, 14, 16, 18]);
    // Stopping at frame 100: from 105. Landing at 100 from a move: from 2 ticks into it (pressed at 92).
    assert_eq!(flies::tongue_start_frame(100, false), 105);
    assert_eq!(flies::tongue_start_frame(100, true), 94);
}

#[test]
fn the_tongue_waits_goes_out_faster_and_faster_then_back_in_at_full_reach_and_not_again_till_they_move() {
    let mut sim = flies_sim();
    let mut lengths = Vec::new();
    for _ in 0..60 {
        sim.tick(PlayerInputs::default());
        lengths.push(tongue_length(&sim));
    }
    // Ticks 1 to 60 after stopping. Nothing till 13; a tile at 13, two at 16 (full reach); in at 21, held for 5;
    // then nothing however long they stand.
    let mut expected = Vec::new();
    for tick in 1..=60u32 {
        let length = if tick >= 21 { 0 } else if tick >= 16 { 2 } else if tick >= 13 { 1 } else { 0 };
        expected.push(length);
    }
    assert_eq!(lengths, expected);

    // A hop: in on landing, a tile 2 ticks later, two 5 ticks later, and back in 5 after that.
    sim.tick(press(Input::Right));
    while sim.state.get_player(PlayerId(0)).unwrap().move_state != MoveState::Stationary {
        assert_eq!(tongue_length(&sim), 0);
        sim.tick(PlayerInputs::default());
    }
    let mut lengths = vec![tongue_length(&sim)];
    for _ in 0..10 {
        sim.tick(PlayerInputs::default());
        lengths.push(tongue_length(&sim));
    }
    assert_eq!(lengths, vec![0, 0, 1, 1, 1, 2, 2, 2, 2, 2, 0]);
}

fn press(input : Input) -> PlayerInputs {
    let mut inputs = PlayerInputs::default();
    inputs.set(PlayerId(0), input);
    inputs
}
