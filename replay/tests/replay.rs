use crossy_multi_core::{
    crossy_ruleset::{AliveState, CrossyRulesetFST, WarmupState},
    map::Map,
    player::MoveState,
    player_id_map::PlayerIdMap,
    timeline::{Timeline, TICK_INTERVAL_US},
    Input, PlayerId, PlayerInputs, Pos,
};
use roadtoads_replay::{
    compare_states, Playback, Recorder, Replay, ReplayError, Simulation, Snapshot,
};

fn pair() -> Timeline {
    let mut timeline = Timeline::from_seed(Default::default(), "replay-tests");
    timeline.add_player(PlayerId(1), Pos::new_coord(8, 10));
    timeline.add_player(PlayerId(2), Pos::new_coord(9, 10));
    timeline
}

fn capture(timeline: &Timeline) -> Snapshot {
    Snapshot::capture(timeline.top_state(), &timeline.map)
}

fn inputs(player: u8, input: Input) -> PlayerInputs {
    let mut inputs = PlayerInputs::new();
    inputs.set(PlayerId(player), input);
    inputs
}

fn record(mut timeline: Timeline, commands: Vec<PlayerInputs>) -> Replay {
    let mut recorder = Recorder::new(capture(&timeline)).unwrap();
    for inputs in commands {
        let before = capture(&timeline);
        timeline.tick(Some(inputs.clone()), TICK_INTERVAL_US);
        recorder
            .record(&before, inputs, &capture(&timeline))
            .unwrap();
    }
    recorder.finish()
}

fn pushing() -> Replay {
    let commands = (1..=80)
        .map(|frame| match frame {
            1 => inputs(1, Input::Right),
            3 => inputs(2, Input::Left),
            13 => inputs(2, Input::Up),
            17 => inputs(1, Input::Right),
            28 => inputs(2, Input::Left),
            35 => inputs(1, Input::Left),
            47 => inputs(2, Input::Down),
            _ => PlayerInputs::new(),
        })
        .collect();
    record(pair(), commands)
}

fn round_trip(replay: &Replay) -> Replay {
    let mut bytes = Vec::new();
    replay.to_writer(&mut bytes).unwrap();
    Replay::from_reader(bytes.as_slice()).unwrap()
}

#[test]
fn recorded_pushes_replay_after_json_round_trip() {
    let replay = round_trip(&pushing());
    let first = &replay.frames[0].expected_state;
    assert!(first
        .get_player(PlayerId(2))
        .unwrap()
        .is_being_pushed_by(PlayerId(1)));
    assert_eq!(replay.frames[2].inputs.get(PlayerId(2)), Input::Left);
    let final_snapshot = replay.verify().unwrap();
    assert!(
        compare_states(&replay.end.expected_state, &final_snapshot.state)
            .unwrap()
            .is_none()
    );
    assert_eq!(replay.frames.len(), 80);
}

#[test]
fn restore_each_frame_replays_the_correct_suffix() {
    let replay = round_trip(&pushing());
    let expected = replay.verify().unwrap();
    let mut playback = Playback::new(&replay).unwrap();
    for frame in (0..=80).rev() {
        playback.restore(frame).unwrap();
        assert_eq!(playback.state().frame_id, frame);
        let mut advanced = 0;
        while playback.advance().unwrap() {
            advanced += 1;
        }
        assert_eq!(advanced, 80 - frame);
        assert!(compare_states(&expected.state, playback.state())
            .unwrap()
            .is_none());
    }
}

#[test]
fn checkpoint_retains_mid_move_state_and_its_inputs() {
    let mut timeline = pair();
    timeline.tick(Some(inputs(1, Input::Right)), TICK_INTERVAL_US);
    let snapshot = capture(&timeline);
    let mut simulation = Simulation::from_snapshot(&snapshot).unwrap();
    assert_eq!(
        simulation.state().player_inputs.get(PlayerId(1)),
        Input::Right
    );
    assert!(matches!(
        simulation
            .state()
            .get_player(PlayerId(1))
            .unwrap()
            .move_state,
        MoveState::Moving(_)
    ));
    for _ in 0..15 {
        simulation.advance(PlayerInputs::new()).unwrap();
    }
    simulation.restore(&snapshot).unwrap();
    assert!(compare_states(&snapshot.state, simulation.state())
        .unwrap()
        .is_none());
    assert_eq!(simulation.map().get_seed(), snapshot.map_seed);
}

#[test]
fn preserves_nonzero_initial_frame_and_time() {
    let mut timeline = pair();
    for _ in 0..17 {
        timeline.tick(None, TICK_INTERVAL_US);
    }
    let replay = round_trip(&record(
        timeline,
        vec![inputs(1, Input::Up), PlayerInputs::new()],
    ));
    assert_eq!(replay.header.initial.state.frame_id, 17);
    assert_eq!(replay.frames[0].frame_id, 18);
    assert_eq!(
        replay.verify().unwrap().state.time_us,
        19 * TICK_INTERVAL_US
    );
    let mut playback = Playback::new(&replay).unwrap();
    assert!(playback.restore(16).is_err());
    assert!(playback.restore(20).is_err());
    playback.restore(18).unwrap();
    assert!(playback.advance().unwrap());
    assert_eq!(playback.state().frame_id, 19);
}

#[test]
fn reports_first_divergent_frame_and_field() {
    let mut replay = pushing();
    replay.frames[4]
        .expected_state
        .get_player_mut(PlayerId(1))
        .unwrap()
        .pos = Pos::new_coord(12, 10);
    let error = replay.verify().unwrap_err();
    match &error {
        ReplayError::StateMismatch {
            frame_id,
            context,
            difference,
        } => {
            assert_eq!(*frame_id, 5);
            assert_eq!(*context, "replay diverged");
            assert_eq!(difference.path, "$.player_states.inner[1].pos.Coord.x");
            assert_eq!(difference.expected, Some(serde_json::json!(12)));
            assert_eq!(difference.actual, Some(serde_json::json!(8)));
        }
        _ => panic!("unexpected error: {error}"),
    }
    assert!(error.to_string().contains("frame 5"));
}

#[test]
fn detects_rule_and_input_state_differences_not_only_positions() {
    let replay = pushing();
    let expected = &replay.frames[0].expected_state;
    let mut actual = expected.clone();
    actual.rules_state.config.required_win_count += 1;
    assert_eq!(
        compare_states(expected, &actual).unwrap().unwrap().path,
        "$.rules_state.config.required_win_count"
    );
    actual = expected.clone();
    actual.player_inputs = PlayerInputs::new();
    assert_eq!(
        compare_states(expected, &actual).unwrap().unwrap().path,
        "$.player_inputs.inputs[0]"
    );
}

#[test]
fn rejects_unrecorded_joins_config_changes_and_seed_changes() {
    let timeline = pair();
    let initial = capture(&timeline);
    for mutation in ["join", "config", "seed"] {
        let mut recorder = Recorder::new(initial.clone()).unwrap();
        let mut before = initial.clone();
        match mutation {
            "join" => before.state = before.state.add_player(PlayerId(3), Pos::new_coord(12, 10)),
            "config" => before.state.rules_state.config.minimum_players = 1,
            "seed" => before.map_seed = before.map_seed.wrapping_add(1),
            _ => unreachable!(),
        }
        let mut simulation = Simulation::from_snapshot(&before).unwrap();
        simulation.advance(PlayerInputs::new()).unwrap();
        let error = recorder
            .record(&before, PlayerInputs::new(), &simulation.save())
            .unwrap_err();
        let message = error.to_string();
        assert!(
            message.contains("unrecorded mutation") || message.contains("map seed changed"),
            "{message}"
        );
        assert!(recorder.finish().frames.is_empty());
    }
}

#[test]
fn simulation_driven_lobby_drowning_is_recordable_and_does_not_resurrect() {
    let mut timeline = Timeline::from_seed(Default::default(), "drowning");
    timeline.add_player(PlayerId(1), Pos::new_coord(3, 13));
    let mut commands = vec![PlayerInputs::new(); 20];
    commands[0] = inputs(1, Input::Down);
    let replay = round_trip(&record(timeline, commands));
    let expected = replay.verify().unwrap();
    assert!(!expected.state.player_states.contains(PlayerId(1)));
    let mut playback = Playback::new(&replay).unwrap();
    playback.restore(3).unwrap();
    while playback.advance().unwrap() {}
    assert!(!playback.state().player_states.contains(PlayerId(1)));
}

#[test]
fn round_transition_and_fresh_map_cache_replay_identically() {
    let mut timeline = pair();
    let state = timeline.top_state_mut_unsafe();
    state.rules_state.fst = CrossyRulesetFST::RoundWarmup(WarmupState {
        remaining_us: 2 * TICK_INTERVAL_US,
        time_full_us: 2 * TICK_INTERVAL_US,
        alive_states: PlayerIdMap::seed_from(&state.player_states, AliveState::Alive),
        win_counts: PlayerIdMap::seed_from(&state.player_states, 0),
        round_id: 1,
    });
    for id in [PlayerId(1), PlayerId(2)] {
        state.get_player_mut(id).unwrap().pos = Pos::new_coord(7 + id.0 as i32, 16);
    }
    // Generate more than simulation needs, as a renderer can do before recording.
    timeline.map.get_row(1, -40);
    let replay = round_trip(&record(timeline, vec![PlayerInputs::new(); 20]));
    assert!(matches!(
        replay.frames[2].expected_state.rules_state.fst,
        CrossyRulesetFST::Round(_)
    ));
    replay.verify().unwrap();
    let mut playback = Playback::new(&replay).unwrap();
    for frame in [1, 2, 3, 10] {
        playback.restore(frame).unwrap();
        while playback.advance().unwrap() {}
    }
}

#[test]
fn exact_map_seed_is_not_hashed_again() {
    let timeline = pair();
    let snapshot = capture(&timeline);
    assert_ne!(Map::new(snapshot.map_seed).get_seed(), snapshot.map_seed);
    let simulation = Simulation::from_snapshot(&snapshot).unwrap();
    assert_eq!(simulation.map().get_seed(), snapshot.map_seed);
    for y in (-40..=10).rev() {
        let expected = serde_json::to_value(timeline.map.get_row(1, y)).unwrap();
        let actual = serde_json::to_value(simulation.map().get_row(1, y)).unwrap();
        assert_eq!(expected, actual, "row {y}");
    }
}

#[test]
fn validates_format_simulation_version_timestep_and_complete_frames() {
    let original = pushing();
    for corruption in [
        "format",
        "simulation",
        "tick",
        "gap",
        "duplicate",
        "time",
        "input",
        "end",
        "missing",
    ] {
        let mut replay = original.clone();
        match corruption {
            "format" => replay.header.format_version += 1,
            "simulation" => replay.header.simulation_version = "another-build".to_owned(),
            "tick" => replay.header.tick_interval_us = 0,
            "gap" => replay.frames[2].frame_id += 1,
            "duplicate" => replay.frames[2].frame_id -= 1,
            "time" => replay.frames[2].expected_state.time_us += 1,
            "input" => replay.frames[2].inputs = PlayerInputs::new(),
            "end" => replay.end.frame_id += 1,
            "missing" => {
                replay.frames.pop();
            }
            _ => unreachable!(),
        }
        let json = serde_json::to_vec(&replay).unwrap();
        assert!(
            Replay::from_reader(json.as_slice()).is_err(),
            "{corruption}"
        );
    }
}

#[test]
fn rejects_truncation_unknown_fields_and_inconsistent_end_state() {
    let replay = pushing();
    let mut json = serde_json::to_vec(&replay).unwrap();
    json.truncate(json.len() - 10);
    assert!(matches!(
        Replay::from_reader(json.as_slice()),
        Err(ReplayError::Json(_))
    ));
    let mut value = serde_json::to_value(&replay).unwrap();
    value["unexpected"] = true.into();
    assert!(Replay::from_reader(value.to_string().as_bytes()).is_err());
    let mut bad_end = replay;
    bad_end.end.expected_state.rules_state.game_id += 1;
    assert!(bad_end.validate().is_err());
}

#[test]
fn empty_recording_round_trips_without_advancing() {
    let replay = round_trip(&record(pair(), vec![]));
    let result = replay.verify().unwrap();
    assert_eq!(result.state.frame_id, 0);
    let mut playback = Playback::new(&replay).unwrap();
    assert!(!playback.advance().unwrap());
    playback.restore(0).unwrap();
    assert!(playback.restore(1).is_err());
}

#[test]
fn overflow_and_unserializable_states_return_errors() {
    for clock in ["frame", "time"] {
        let mut snapshot = capture(&pair());
        match clock {
            "frame" => snapshot.state.frame_id = u32::MAX,
            "time" => snapshot.state.time_us = u32::MAX,
            _ => unreachable!(),
        }
        let mut simulation = Simulation::from_snapshot(&snapshot).unwrap();
        assert!(simulation.advance(PlayerInputs::new()).is_err());
        assert!(compare_states(&snapshot.state, simulation.state())
            .unwrap()
            .is_none());
    }
    let mut snapshot = capture(&pair());
    if let CrossyRulesetFST::Lobby { raft_pos, .. } = &mut snapshot.state.rules_state.fst {
        *raft_pos = f32::NAN;
    }
    assert!(Recorder::new(snapshot.clone()).is_err());
    assert!(Simulation::from_snapshot(&snapshot).is_err());
}

#[test]
fn writing_errors_are_not_silently_ignored() {
    struct FailedWriter;
    impl std::io::Write for FailedWriter {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "read-only",
            ))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    assert!(pushing().to_writer(FailedWriter).is_err());
}

#[test]
fn persistent_pushing_fixture_replays_and_restores() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("pushing.replay.json");
    let replay = Replay::load(path).unwrap();
    assert_eq!(replay.frames.len(), 24);
    assert!(replay.frames[0]
        .expected_state
        .get_player(PlayerId(2))
        .unwrap()
        .is_being_pushed_by(PlayerId(1)));
    replay.verify().unwrap();
    let mut playback = Playback::new(&replay).unwrap();
    playback.restore(3).unwrap();
    while playback.advance().unwrap() {}
    assert_eq!(playback.state().frame_id, 24);
}

#[test]
fn recordings_outlive_the_live_timeline_history() {
    let mut commands = vec![PlayerInputs::new(); 600];
    commands[88] = inputs(1, Input::Up);
    let replay = record(pair(), commands);
    replay.verify().unwrap();
    let mut playback = Playback::new(&replay).unwrap();
    playback.restore(88).unwrap();
    assert!(playback.advance().unwrap());
    assert_eq!(playback.state().frame_id, 89);
    assert_eq!(playback.state().player_inputs.get(PlayerId(1)), Input::Up);
    assert!(matches!(
        playback.state().get_player(PlayerId(1)).unwrap().move_state,
        MoveState::Moving(_)
    ));
    while playback.advance().unwrap() {}
    assert_eq!(
        playback.state().get_player(PlayerId(1)).unwrap().pos,
        Pos::new_coord(8, 9)
    );
}
