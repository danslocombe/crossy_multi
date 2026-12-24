use super::*;
use crossy_multi_core::crossy_ruleset::GameConfig;
use crossy_multi_core::{CoordPos, Input};
use crate::checksum::checksum;
use crossy_multi_core::events::Event;
use crossy_multi_core::blocks::BlockId;
use crossy_multi_core::{PlayerId, Pos};

const SEED : u32 = 99;

fn start_state() -> GameState {
    let mut config = GameConfig::default();
    config.bypass_lobby = true;
    let mut state = GameState::new(config);
    state = state.add_player(PlayerId(0), Pos::Coord(CoordPos::new(8, 12)));
    state = state.add_player(PlayerId(1), Pos::Coord(CoordPos::new(11, 12)));
    state
}

// Player 0 and 1 press something every few frames, mostly up.
fn true_inputs(frame : u32) -> PlayerInputs {
    let mut inputs = PlayerInputs::new();
    for p in 0..2u32 {
        let h = (frame.wrapping_mul(2654435761) ^ (p + 1).wrapping_mul(40503)) >> 7;
        let input = if h % 11 != 0 {
            Input::None
        }
        else {
            match (h >> 5) % 5 {
                0 => Input::Left,
                1 => Input::Right,
                _ => Input::Up,
            }
        };
        inputs.set(PlayerId(p as u8), input);
    }
    inputs
}

// What a peer that gets player 1's inputs `lag` frames late simulates: no new press until they arrive.
fn predicted_inputs(frame : u32, known_up_to : u32) -> PlayerInputs {
    let mut inputs = true_inputs(frame);
    if frame > known_up_to {
        inputs.set(PlayerId(1), Input::None);
    }
    inputs
}

#[test]
fn correcting_and_replaying_matches_simulating_with_the_right_inputs() {
    let lag = 6;
    let mut timeline = Timeline::new(start_state(), Map::exact_seed(SEED), 8);
    let mut reference = Sim::new(start_state(), Map::exact_seed(SEED));
    // The reference's checksum after each frame (index = frame).
    let mut reference_sums = vec![checksum(&reference.state)];
    let mut replayed = 0;

    for frame in 1..=1500u32 {
        // Player 1's inputs for frame - lag arrive: every frame up to there is now right.
        let known_up_to = frame.saturating_sub(lag);
        if known_up_to >= 1 {
            timeline.correct_inputs(known_up_to, &predicted_inputs(known_up_to, known_up_to));
        }
        replayed += timeline.replay();
        if known_up_to >= 1 {
            assert_eq!(checksum(timeline.state_at(known_up_to).unwrap()), reference_sums[known_up_to as usize], "frame {}", known_up_to);
        }

        timeline.tick(predicted_inputs(frame, known_up_to));
        reference.tick(true_inputs(frame));
        reference_sums.push(checksum(&reference.state));
    }

    // Player 1 did press things, so there was something to correct.
    assert!(replayed > 0);

    for f in (1500 - lag + 1)..=1500 {
        timeline.correct_inputs(f, &true_inputs(f));
    }
    assert!(timeline.replay() <= lag);
    assert_eq!(checksum(timeline.top_state()), checksum(&reference.state));
}

#[test]
fn correcting_with_the_same_inputs_replays_nothing() {
    let mut timeline = Timeline::new(start_state(), Map::exact_seed(SEED), 4);
    for frame in 1..=10 {
        timeline.tick(true_inputs(frame));
    }
    assert!(!timeline.correct_inputs(9, &true_inputs(9)));
    assert!(!timeline.needs_replay());
    assert_eq!(timeline.replay(), 0);
}

#[test]
fn only_the_last_history_frames_can_be_corrected() {
    let mut state = start_state();
    state.frame_id = 100;
    let mut timeline = Timeline::new(state, Map::exact_seed(SEED), 4);

    // Nothing before the start.
    assert!(!timeline.can_correct(100));
    assert!(timeline.state_at(100).is_some());
    assert!(timeline.state_at(99).is_none());

    for frame in 101..=110 {
        timeline.tick(true_inputs(frame));
    }
    assert!(timeline.can_correct(110));
    assert!(timeline.can_correct(107));
    assert!(!timeline.can_correct(106));
    assert!(!timeline.can_correct(111));
    assert_eq!(timeline.oldest_frame(), 106);
    assert_eq!(timeline.state_at(106).unwrap().frame_id, 106);
    assert!(timeline.state_at(105).is_none());
}

// Dev tools change the top state directly; a replay from before keeps what they did only if it's from after.
#[test]
fn changes_to_the_top_state_are_kept_in_the_history() {
    let mut timeline = Timeline::new(start_state(), Map::exact_seed(SEED), 4);
    for frame in 1..=5 {
        timeline.tick(true_inputs(frame));
    }
    timeline.top_state_mut_unsafe().rules_state.config.invincible = true;
    timeline.tick(true_inputs(6));
    assert!(timeline.state_at(5).unwrap().rules_state.config.invincible);
    timeline.correct_inputs(6, &PlayerInputs::default());
    timeline.replay();
    assert!(timeline.top_state().rules_state.config.invincible);
}

#[test]
fn a_frames_events_are_the_reference_runs_once_its_inputs_are_corrected() {
    let lag = 6;
    let mut timeline = Timeline::new(start_state(), Map::exact_seed(SEED), 8);
    let mut reference = Sim::new(start_state(), Map::exact_seed(SEED));
    // The reference's events in each frame (index = frame).
    let mut reference_events : Vec<Vec<Event>> = vec![Vec::new()];
    let mut hops = 0;

    for frame in 1..=1500u32 {
        let known_up_to = frame.saturating_sub(lag);
        if known_up_to >= 1 {
            timeline.correct_inputs(known_up_to, &predicted_inputs(known_up_to, known_up_to));
        }
        timeline.replay();
        if known_up_to >= 1 {
            assert_eq!(timeline.events_at(known_up_to).unwrap(), &reference_events[known_up_to as usize][..], "frame {}", known_up_to);
        }

        timeline.tick(predicted_inputs(frame, known_up_to));
        reference.tick(true_inputs(frame));
        for event in reference.events.iter() {
            if let Event::Hop { .. } = event {
                hops += 1;
            }
        }
        reference_events.push(reference.events.clone());
    }

    // Players hopped, so there were events to get right.
    assert!(hops > 0);
}

#[test]
fn a_shown_state_keeps_nothing_before_it() {
    let mut timeline = Timeline::new(start_state(), Map::exact_seed(SEED), 8);
    for frame in 1..=20u32 {
        timeline.tick(true_inputs(frame));
    }
    let mut other = Sim::new(start_state(), Map::exact_seed(SEED));
    for frame in 1..=30u32 {
        other.tick(true_inputs(frame));
    }

    timeline.show_state(&other.state);
    assert_eq!(timeline.top_frame(), 30);
    assert!(timeline.state_at(29).is_none());
    assert!(timeline.events_at(30).is_none());
}


// A hop that pushes a block is derived state too: correcting the input that pushed it replays the push out again.
#[test]
fn correcting_a_hop_into_a_block_replays_the_push() {
    let mut state = GameState::new(GameConfig::default());
    state = state.add_player(PlayerId(0), Pos::new_coord(4, 10));
    let mut timeline = Timeline::new(state.clone(), Map::new(0), 8);
    let mut down = PlayerInputs::new();
    down.set(PlayerId(0), Input::Down);

    let block_id = BlockId { round_id : 0, region_index : 0, slot : 0 };
    timeline.tick(down);
    assert!(timeline.top_state().blocks.block(block_id).unwrap().is_moving());

    timeline.correct_inputs(1, &PlayerInputs::default());
    assert!(timeline.replay() >= 1);

    let mut reference = Sim::new(state, Map::new(0));
    reference.tick(PlayerInputs::default());
    assert_eq!(checksum(timeline.top_state()), checksum(&reference.state));
    assert_eq!(timeline.top_state().blocks.block(block_id).unwrap().pos, CoordPos::new(4, 11));
    assert!(!timeline.top_state().blocks.block(block_id).unwrap().is_moving());
}
