use crossy_multi_core::{
    crossy_ruleset::{AliveState, CrossyRulesetFST, WarmupState},
    map::Map,
    player_id_map::PlayerIdMap,
    timeline::{Timeline, TICK_INTERVAL_US},
    Input, PlayerId, PlayerInputs, Pos,
};
use roadtoads_replay::{compare_states, LiveRecording, Playback, Replay};

fn pair() -> Timeline {
    let mut timeline = Timeline::from_seed(Default::default(), "live-recording");
    timeline.add_player(PlayerId(1), Pos::new_coord(8, 10));
    timeline.add_player(PlayerId(2), Pos::new_coord(9, 10));
    timeline
}

fn right() -> PlayerInputs {
    let mut inputs = PlayerInputs::new();
    inputs.set(PlayerId(1), Input::Right);
    inputs
}

#[test]
fn disabled_recording_preserves_the_normal_tick() {
    let mut recording = LiveRecording::default();
    let mut timeline = pair();
    let mut expected = timeline.clone();
    for inputs in [right(), PlayerInputs::new()] {
        expected.tick(Some(inputs.clone()), TICK_INTERVAL_US);
        recording.tick(&mut timeline, inputs).unwrap();
        assert!(compare_states(expected.top_state(), timeline.top_state())
            .unwrap()
            .is_none());
    }
    assert!(!recording.is_recording());
    assert!(!recording.has_unsaved_capture());
    assert!(recording.replay().is_none());
}

#[test]
fn live_tick_records_pushing_commands_and_restores_after_serialization() {
    let fixture =
        Replay::from_reader(include_bytes!("fixtures/pushing.replay.json").as_slice()).unwrap();
    let mut timeline = Timeline {
        states: [fixture.header.initial.state.clone()].into(),
        map: Map::exact_seed(fixture.header.initial.map_seed),
    };
    let mut recording = LiveRecording::default();
    recording.start(&timeline).unwrap();
    for frame in &fixture.frames {
        recording.tick(&mut timeline, frame.inputs.clone()).unwrap();
        recording.check_current(&timeline).unwrap();
        assert!(compare_states(&frame.expected_state, timeline.top_state())
            .unwrap()
            .is_none());
    }
    recording.stop().unwrap();
    let mut bytes = Vec::new();
    recording.replay().unwrap().to_writer(&mut bytes).unwrap();
    let replay = Replay::from_reader(bytes.as_slice()).unwrap();
    assert_eq!(replay.end.frame_count, fixture.end.frame_count);
    assert!(
        compare_states(timeline.top_state(), &replay.verify().unwrap().state)
            .unwrap()
            .is_none()
    );
    let mut playback = Playback::new(&replay).unwrap();
    playback.restore(3).unwrap();
    while playback.advance().unwrap() {}
    assert!(compare_states(timeline.top_state(), playback.state())
        .unwrap()
        .is_none());
}

#[test]
fn lifecycle_rejects_empty_rosters_and_preserves_unsaved_captures() {
    let mut recording = LiveRecording::default();
    let empty = Timeline::new(Default::default());
    assert!(recording.start(&empty).is_err());
    assert!(recording.stop().is_err());
    assert!(recording.discard().is_err());

    let mut timeline = pair();
    timeline.tick(Some(right()), TICK_INTERVAL_US);
    recording.start(&timeline).unwrap();
    assert!(recording.start(&timeline).is_err());
    assert!(recording.discard().is_err());
    recording.tick(&mut timeline, PlayerInputs::new()).unwrap();
    recording.stop().unwrap();
    assert!(recording.stop().is_err());
    assert!(recording.start(&timeline).is_err());
    let replay = recording.replay().unwrap();
    assert_eq!(replay.header.initial.state.frame_id, 1);
    assert_eq!(replay.header.initial.state.player_inputs, right());
    assert_eq!(replay.end.frame_id, 2);
    assert_eq!(replay.end.frame_count, 1);
    replay.verify().unwrap();

    recording.tick(&mut timeline, right()).unwrap();
    assert_eq!(timeline.top_state().frame_id, 3);
    assert_eq!(recording.replay().unwrap().end.frame_id, 2);
    recording.discard().unwrap();
    assert!(recording.replay().is_none());
    recording.start(&timeline).unwrap();
    assert!(recording.is_recording());
}

#[test]
fn checks_without_ticks_detect_external_mutations_and_retain_the_prefix() {
    for mutation in ["join", "remove", "config", "rules", "seed", "reset"] {
        let mut timeline = pair();
        let mut recording = LiveRecording::default();
        recording.start(&timeline).unwrap();
        recording.tick(&mut timeline, right()).unwrap();

        // No ticks while paused must not add frames or stop the recording.
        recording.check_current(&timeline).unwrap();
        recording.check_current(&timeline).unwrap();
        assert!(recording.is_recording());
        assert_eq!(recording.replay().unwrap().end.frame_count, 1);

        match mutation {
            "join" => timeline.add_player(PlayerId(3), Pos::new_coord(12, 10)),
            "remove" => timeline.remove_player(PlayerId(2)),
            "config" => {
                timeline
                    .top_state_mut_unsafe()
                    .rules_state
                    .config
                    .minimum_players = 1;
            }
            "rules" => timeline.set_game_id(123),
            "seed" => timeline.map = Map::exact_seed(timeline.map.get_seed().wrapping_add(1)),
            "reset" => timeline = pair(),
            _ => unreachable!(),
        }
        let frame_before_check = timeline.top_state().frame_id;
        let error = recording.check_current(&timeline).unwrap_err();
        assert!(
            error.to_string().contains("unrecorded mutation")
                || error.to_string().contains("map seed changed"),
            "{mutation}: {error}"
        );
        assert_eq!(timeline.top_state().frame_id, frame_before_check);
        assert!(!recording.is_recording());
        assert!(recording.has_unsaved_capture());
        let replay = recording.replay().unwrap();
        assert_eq!(replay.end.frame_count, 1);
        replay.verify().unwrap();
        recording.check_current(&timeline).unwrap();
    }
}

#[test]
fn joining_during_input_polling_stops_capture_but_gameplay_advances_once() {
    let mut timeline = pair();
    let mut recording = LiveRecording::default();
    recording.start(&timeline).unwrap();
    recording.tick(&mut timeline, right()).unwrap();
    timeline.add_player(PlayerId(3), Pos::new_coord(12, 10));
    let mut expected = timeline.clone();
    expected.tick(Some(PlayerInputs::new()), TICK_INTERVAL_US);

    assert!(recording.tick(&mut timeline, PlayerInputs::new()).is_err());
    assert!(!recording.is_recording());
    assert!(compare_states(expected.top_state(), timeline.top_state())
        .unwrap()
        .is_none());
    let replay = recording.replay().unwrap();
    assert_eq!(replay.end.frame_count, 1);
    assert!(!replay
        .end
        .expected_state
        .player_states
        .contains(PlayerId(3)));
    replay.verify().unwrap();
}

#[test]
fn simulation_deaths_are_not_mistaken_for_external_roster_edits() {
    let mut timeline = Timeline::from_seed(Default::default(), "drowning");
    timeline.add_player(PlayerId(1), Pos::new_coord(3, 13));
    let mut recording = LiveRecording::default();
    recording.start(&timeline).unwrap();
    let mut down = PlayerInputs::new();
    down.set(PlayerId(1), Input::Down);
    recording.tick(&mut timeline, down).unwrap();
    for _ in 1..20 {
        recording.tick(&mut timeline, PlayerInputs::new()).unwrap();
        recording.check_current(&timeline).unwrap();
    }
    assert!(recording.is_recording());
    assert!(!timeline.top_state().player_states.contains(PlayerId(1)));
    recording.replay().unwrap().verify().unwrap();
}

#[test]
fn simulation_round_transitions_and_renderer_map_caching_keep_recording() {
    let mut timeline = pair();
    let state = timeline.top_state_mut_unsafe();
    state.rules_state.fst = CrossyRulesetFST::RoundWarmup(WarmupState {
        remaining_us: 2 * TICK_INTERVAL_US,
        time_full_us: 2 * TICK_INTERVAL_US,
        alive_states: PlayerIdMap::seed_from(&state.player_states, AliveState::Alive),
        win_counts: PlayerIdMap::seed_from(&state.player_states, 0),
        round_id: 1,
    });
    let mut recording = LiveRecording::default();
    recording.start(&timeline).unwrap();
    timeline.map.get_row(1, -40);
    for _ in 0..4 {
        recording.tick(&mut timeline, PlayerInputs::new()).unwrap();
        recording.check_current(&timeline).unwrap();
    }
    assert!(recording.is_recording());
    assert!(matches!(
        timeline.top_state().rules_state.fst,
        CrossyRulesetFST::Round(_)
    ));
    recording.replay().unwrap().verify().unwrap();
}
