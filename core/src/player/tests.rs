use super::*;
use crate::crossy_ruleset::GameConfig;
use crate::map::Map;
use crate::sim::Sim;

// Player 2: where they stand, whether they're hopping somewhere, and whether they're in the round.
struct Other {
    pos : (i32, i32),
    hopping_to : Option<(i32, i32)>,
    play : PlayState,
}

fn standing(x : i32, y : i32, play : PlayState) -> Other {
    Other { pos : (x, y), hopping_to : None, play }
}

// Player 0 at (9, 7) hops right into (10, 7), where player 1 is hopping up to from (10, 8): it pushes player 1 right,
// on from (10, 8) before halfway or from (10, 7) past it. Player 2 is `other`. In the lobby (open ground x 2 to 17,
// y 4 to 13). One tick.
fn push_into_hop(past_halfway : bool, other : Other) -> Sim {
    let mut state = GameState::new(GameConfig::default());
    state = state.add_player(PlayerId(0), Pos::new_coord(9, 7));
    state = state.add_player(PlayerId(1), Pos::new_coord(10, 8));
    state = state.add_player(PlayerId(2), Pos::new_coord(other.pos.0, other.pos.1));

    let mut hop = MovingState::new(0, Pos::new_coord(10, 7));
    if past_halfway {
        hop.remaining_ticks = 1;
    }
    assert_eq!(hop.past_halfway(), past_halfway);
    state.get_player_mut(PlayerId(1)).unwrap().move_state = MoveState::Moving(hop);

    let player_2 = state.get_player_mut(PlayerId(2)).unwrap();
    player_2.play = other.play;
    if let Some((x, y)) = other.hopping_to {
        player_2.move_state = MoveState::Moving(MovingState::new(0, Pos::new_coord(x, y)));
    }

    let mut sim = Sim::new(state, Map::new(0));
    let mut inputs = PlayerInputs::default();
    inputs.set(PlayerId(0), Input::Right);
    sim.tick(inputs);
    sim
}

// Where player 1 was pushed to, if they were.
fn pushed_to(sim : &Sim) -> Option<Pos> {
    if let MoveState::Moving(moving) = sim.state.get_player(PlayerId(1)).unwrap().move_state {
        if moving.push_info.pushed_by == Some(PlayerId(0)) {
            return Some(moving.target);
        }
    }
    None
}

fn pusher_moved(sim : &Sim) -> bool {
    sim.state.get_player(PlayerId(0)).unwrap().move_state != MoveState::Stationary
}

// The audit's first bug: a push checked the tile next to where the player stood, but moved them on from where they
// were hopping to (past halfway), onto someone else. Both sides of halfway, with each tile taken in turn.
#[test]
fn a_push_past_halfway_is_blocked_by_whoever_is_beside_the_hop_target() {
    let sim = push_into_hop(true, standing(11, 7, PlayState::Playing));
    assert_eq!(pushed_to(&sim), None);
    assert!(!pusher_moved(&sim));
}

#[test]
fn a_push_past_halfway_goes_on_from_the_hop_target() {
    let sim = push_into_hop(true, standing(11, 8, PlayState::Playing));
    assert_eq!(pushed_to(&sim), Some(Pos::new_coord(11, 7)));
    assert!(pusher_moved(&sim));
}

#[test]
fn a_push_before_halfway_is_blocked_by_whoever_is_beside_the_player() {
    let sim = push_into_hop(false, standing(11, 8, PlayState::Playing));
    assert_eq!(pushed_to(&sim), None);
    assert!(!pusher_moved(&sim));
}

#[test]
fn a_push_before_halfway_goes_on_from_where_the_player_is() {
    let sim = push_into_hop(false, standing(11, 7, PlayState::Playing));
    assert_eq!(pushed_to(&sim), Some(Pos::new_coord(11, 8)));
    assert!(pusher_moved(&sim));
}

// The audit's second bug: players not in the round (waiting for the next, or out of it) are hidden, and blocked
// pushes all the same.
#[test]
fn a_waiting_player_does_not_block_a_push() {
    let sim = push_into_hop(true, standing(11, 7, PlayState::Waiting));
    assert_eq!(pushed_to(&sim), Some(Pos::new_coord(11, 7)));
}

#[test]
fn an_out_player_hopping_to_the_tile_does_not_block_a_push() {
    let other = Other { pos : (12, 7), hopping_to : Some((11, 7)), play : PlayState::Out };
    let sim = push_into_hop(true, other);
    assert_eq!(pushed_to(&sim), Some(Pos::new_coord(11, 7)));
}
