use super::*;
use crate::game::{GameState, Input, Join, PlayerInputs};
use crate::sim::Sim;

// A full game (MAX_PLAYERS) in a round's cooldown with nobody left alive, its last tick due next.
fn full_game_ending_a_round_with_no_winner() -> Sim {
    let mut config = GameConfig::default();
    config.bypass_lobby = true;
    let mut state = GameState::new(config);
    for i in 0..crate::player_id_map::MAX_PLAYERS {
        state = state.add_player(PlayerId(i as u8), Pos::Coord(CoordPos::new(2 + i as i32 * 2, 16)));
    }
    for id in state.player_states.valid_ids() {
        state.player_states.get_mut(id).unwrap().play = PlayState::Out;
    }
    state.rules_state.fst = RoundCooldown(CooldownState {
        remaining_ticks : 1,
        round_state : RoundState {
            screen_y : 0,
            round_id : 1,
        },
    });
    Sim::new(state, Map::new("ruleset_test"))
}

// Found by the rollback harness (lobby soaks over-full, a machine leaving mid-round): a player leaving makes room for
// a full game's next joiner, who waits for the next lineup and is in it with no wins.
#[test]
fn a_player_leaving_mid_round_makes_room_for_a_joiner() {
    let mut sim = full_game_ending_a_round_with_no_winner();

    let mut inputs = PlayerInputs::default();
    inputs.leaves.push(PlayerId(3));
    inputs.joins.push(Join { player : PlayerId(20), bot : false });
    sim.tick(inputs);
    assert!(sim.state.get_player(PlayerId(3)).is_none());
    let joiner = sim.state.get_player(PlayerId(20)).unwrap();
    assert_eq!((joiner.play, joiner.wins), (PlayState::Waiting, 0));

    sim.tick(PlayerInputs::default());
    let CrossyRulesetFST::RoundWarmup(warmup) = &sim.state.rules_state.fst else {
        panic!("expected the next round's warmup, got {:?}", sim.state.rules_state.fst);
    };
    assert_eq!(warmup.round_id, 2);
    for (_, player) in sim.state.player_states.iter() {
        assert_eq!((player.play, player.wins), (PlayState::Playing, 0), "{:?}", player.id);
    }
}

// Found by the rollback harness (a machine joining just after everyone else left mid-round): the game's back on the
// lobby's map (round 0), so the one left goes back to the lobby's line. Left up the round, a machine joining then
// (its map is only ever generated for the state it's welcomed with: the lobby's) read rows it never generated.
#[test]
fn everyone_else_leaving_mid_round_goes_back_to_the_lobby_line() {
    let mut config = GameConfig::default();
    config.bypass_lobby = true;
    let mut state = GameState::new(config);
    state = state.add_player(PlayerId(0), Pos::Coord(CoordPos::new(10, -100)));
    state = state.add_player(PlayerId(1), Pos::Coord(CoordPos::new(12, -100)));
    state.rules_state.fst = Round(RoundState {
        screen_y : -106,
        round_id : 1,
    });
    let mut sim = Sim::new(state, Map::new("ruleset_test"));

    let mut inputs = PlayerInputs::default();
    inputs.leaves.push(PlayerId(1));
    sim.tick(inputs);
    assert!(matches!(sim.state.rules_state.fst, EndAllLeft(_)), "{:?}", sim.state.rules_state.fst);
    let player = sim.state.get_player(PlayerId(0)).unwrap();
    let Pos::Coord(pos) = player.pos else {
        panic!("expected a tile, got {:?}", player.pos);
    };
    assert_eq!(pos.y, 11);

    // A machine joining now: the same state on a map with only the lobby generated. Walking about reads only that.
    let mut joiner = Sim::new(sim.state.clone(), Map::new("ruleset_test"));
    for input in [Input::Up, Input::None, Input::None, Input::None, Input::None, Input::None, Input::None, Input::None, Input::None, Input::Left] {
        let mut inputs = PlayerInputs::default();
        inputs.set(PlayerId(0), input);
        joiner.tick(inputs.clone());
        sim.tick(inputs);
    }
    assert_eq!(joiner.state.get_player(PlayerId(0)), sim.state.get_player(PlayerId(0)));
}

// The audit's third bug: at "go" the rules put every player in the round, so someone joining during the countdown
// appeared ahead of the line. Joiners in the countdown (its first tick and its last) wait out the round, and the
// next lineup puts them on the line with everyone else.
#[test]
fn joining_during_the_countdown_waits_for_the_next_lineup() {
    let mut config = GameConfig::default();
    config.bypass_lobby = true;
    let mut state = GameState::new(config);
    state = state.add_player(PlayerId(0), Pos::new_coord(9, 8));
    state = state.add_player(PlayerId(1), Pos::new_coord(11, 8));
    let mut sim = Sim::new(state, Map::new("countdown_join"));
    while !matches!(sim.state.rules_state.fst, RoundWarmup(_)) {
        sim.tick(PlayerInputs::default());
    }

    let mut inputs = PlayerInputs::default();
    inputs.joins.push(Join { player : PlayerId(2), bot : false });
    sim.tick(inputs);

    // To the countdown's last tick: the next one is "go".
    loop {
        let RoundWarmup(warmup) = &sim.state.rules_state.fst else {
            panic!("expected the countdown, got {:?}", sim.state.rules_state.fst);
        };
        if warmup.remaining_ticks == 0 {
            break;
        }
        sim.tick(PlayerInputs::default());
    }
    let mut inputs = PlayerInputs::default();
    inputs.joins.push(Join { player : PlayerId(3), bot : false });
    sim.tick(inputs);
    assert!(matches!(sim.state.rules_state.fst, Round(_)), "{:?}", sim.state.rules_state.fst);

    let racers = [PlayerId(0), PlayerId(1)];
    let joiners = [PlayerId(2), PlayerId(3)];
    for id in racers {
        assert_eq!(sim.state.get_player(id).unwrap().play, PlayState::Playing, "{:?}", id);
    }
    for id in joiners {
        assert_eq!(sim.state.get_player(id).unwrap().play, PlayState::Waiting, "{:?}", id);
    }

    // A minute of the round: the joiners stay out of it.
    for _ in 0..60 * TICKS_PER_SECOND {
        if !matches!(sim.state.rules_state.fst, Round(_)) {
            break;
        }
        sim.tick(PlayerInputs::default());
        for id in joiners {
            assert_eq!(sim.state.get_player(id).unwrap().play, PlayState::Waiting, "{:?}", id);
        }
    }

    // The round's end, then the next lineup: everyone's on the start line.
    let round_state = RoundState { screen_y : sim.state.rules_state.fst.get_screen_y(), round_id : 1 };
    sim.state.rules_state.fst = RoundCooldown(CooldownState { remaining_ticks : 0, round_state });
    sim.tick(PlayerInputs::default());
    assert!(matches!(sim.state.rules_state.fst, RoundWarmup(_)), "{:?}", sim.state.rules_state.fst);
    for (id, player) in sim.state.player_states.iter() {
        assert_eq!(player.play, PlayState::Playing, "{:?}", id);
        let Pos::Coord(pos) = player.pos else {
            panic!("{:?} not on a tile: {:?}", id, player.pos);
        };
        assert_eq!(pos.y, 16, "{:?}", id);
    }
}

// A game of `players` (bypassing the lobby) ticked until its rules are in the phase `in_phase` says.
fn game_in(players : u8, in_phase : fn(&CrossyRulesetFST) -> bool) -> Sim {
    let mut config = GameConfig::default();
    config.bypass_lobby = true;
    config.invincible = true;
    let mut state = GameState::new(config);
    for i in 0..players {
        state = state.add_player(PlayerId(i), Pos::new_coord(5 + i as i32 * 2, 8));
    }
    let mut sim = Sim::new(state, Map::new("leave_phases"));
    for _ in 0..3000 {
        if in_phase(&sim.state.rules_state.fst) {
            return sim;
        }
        sim.tick(PlayerInputs::default());
    }
    panic!("never got there: {:?}", sim.state.rules_state.fst);
}

fn in_warmup(fst : &CrossyRulesetFST) -> bool {
    matches!(fst, RoundWarmup(_))
}

fn in_round(fst : &CrossyRulesetFST) -> bool {
    matches!(fst, Round(_))
}

fn leave(sim : &mut Sim, id : PlayerId) {
    let mut inputs = PlayerInputs::default();
    inputs.leaves.push(id);
    sim.tick(inputs);
}

// Someone leaving in a game: with enough players left it goes on, without it goes back to the lobby at once (through
// the all-left screen), whatever the phase. It used to be checked only in a round, so a countdown ran on to "go"
// with one player left.
#[test]
fn a_game_goes_on_after_a_leave_while_it_has_enough_players() {
    let phases : [fn(&CrossyRulesetFST) -> bool; 2] = [in_warmup, in_round];
    for in_phase in phases {
        let mut sim = game_in(3, in_phase);
        leave(&mut sim, PlayerId(2));
        assert!(in_phase(&sim.state.rules_state.fst), "{:?}", sim.state.rules_state.fst);

        let mut sim = game_in(2, in_phase);
        leave(&mut sim, PlayerId(1));
        assert!(matches!(sim.state.rules_state.fst, EndAllLeft(_)), "{:?}", sim.state.rules_state.fst);
    }

    // The cooldown: a round over, its last tick due, with only one player left.
    let mut sim = game_in(2, in_round);
    let round_state = RoundState { screen_y : 0, round_id : 1 };
    sim.state.rules_state.fst = RoundCooldown(CooldownState { remaining_ticks : 30, round_state });
    leave(&mut sim, PlayerId(1));
    assert!(matches!(sim.state.rules_state.fst, EndAllLeft(_)), "{:?}", sim.state.rules_state.fst);
}

#[test]
fn scene_key_changes_between_rounds_not_between_warmup_and_round() {
    let mut rules = RulesState::new(Default::default());
    assert_eq!(rules.scene_key(), SceneKey { game_id : 0, round_id : 0 });
    rules.game_id = 1;
    rules.fst = RoundWarmup(WarmupState { remaining_ticks : 10, full_ticks : 10, round_id : 1 });
    assert_eq!(rules.scene_key(), SceneKey { game_id : 1, round_id : 1 });
    rules.fst = Round(RoundState { screen_y : 0, round_id : 1 });
    assert_eq!(rules.scene_key(), SceneKey { game_id : 1, round_id : 1 });
    rules.fst = RoundCooldown(CooldownState { remaining_ticks : 10, round_state : RoundState { screen_y : 0, round_id : 1 } });
    assert_eq!(rules.scene_key(), SceneKey { game_id : 1, round_id : 1 });
    rules.fst = RoundWarmup(WarmupState { remaining_ticks : 10, full_ticks : 10, round_id : 2 });
    assert_eq!(rules.scene_key(), SceneKey { game_id : 1, round_id : 2 });
    rules.fst = RoundCooldown(CooldownState { remaining_ticks : 10, round_state : RoundState { screen_y : 0, round_id : 2 } });
    assert_eq!(rules.scene_key(), SceneKey { game_id : 1, round_id : 2 });
    rules.fst = EndWinner(EndWinnerState::new(PlayerId(0)));
    assert_eq!(rules.scene_key(), SceneKey { game_id : 1, round_id : 0 });
}
