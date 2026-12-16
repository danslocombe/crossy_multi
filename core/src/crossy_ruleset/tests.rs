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
    state.rules_state.fst = RoundCooldown(CooldownState {
        remaining_ticks : 1,
        round_state : RoundState {
            screen_y : 0,
            alive_states : PlayerIdMap::seed_from(&state.player_states, AliveState::Dead),
            win_counts : PlayerIdMap::seed_from(&state.player_states, 0),
            round_id : 1,
        },
    });
    Sim::new(state, Map::new("ruleset_test"))
}

// Found by the rollback harness (lobby soaks over-full, a machine leaving mid-round): a player leaving takes their
// wins with them, so a full game's next joiner fits in the win counts when the round ends with no winner.
#[test]
fn a_player_leaving_mid_round_makes_room_in_the_win_counts() {
    let mut sim = full_game_ending_a_round_with_no_winner();

    let mut inputs = PlayerInputs::default();
    inputs.leaves.push(PlayerId(3));
    inputs.joins.push(Join { player : PlayerId(20), bot : false });
    sim.tick(inputs);
    assert!(sim.state.player_states.contains(PlayerId(20)));
    assert!(sim.state.rules_state.fst.winner_counts().get(PlayerId(3)).is_none());

    sim.tick(PlayerInputs::default());
    let CrossyRulesetFST::RoundWarmup(warmup) = &sim.state.rules_state.fst else {
        panic!("expected the next round's warmup, got {:?}", sim.state.rules_state.fst);
    };
    assert_eq!(warmup.win_counts.get(PlayerId(20)), Some(&0));
    assert!(warmup.win_counts.get(PlayerId(3)).is_none());
    assert_eq!(warmup.round_id, 2);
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
        alive_states : PlayerIdMap::seed_from(&state.player_states, AliveState::Alive),
        win_counts : PlayerIdMap::seed_from(&state.player_states, 0),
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
