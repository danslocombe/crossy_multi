use super::*;
use crate::events::{DeathCause, Event};
use crate::player::MOVE_TICKS;

// A lobby (players are alive and can hop about) with players standing at `positions`, ids from 0. The lobby's
// open ground is x 2 to 17, y 4 to 13; its river is row 14.
fn lobby_sim(positions : &[(i32, i32)]) -> Sim {
    let mut state = GameState::new(GameConfig::default());
    for (i, (x, y)) in positions.iter().enumerate() {
        state = state.add_player(PlayerId(i as u8), Pos::new_coord(*x, *y));
    }
    Sim::new(state, Map::new(0))
}

fn press(id : u8, input : Input) -> PlayerInputs {
    let mut inputs = PlayerInputs::default();
    inputs.set(PlayerId(id), input);
    inputs
}

fn hops(events : &[Event]) -> Vec<(Pos, Pos)> {
    let mut hops = Vec::new();
    for event in events.iter() {
        if let Event::Hop { from, to, .. } = event {
            hops.push((*from, *to));
        }
    }
    hops
}

#[test]
fn a_hop_on_the_tick_a_player_lands_is_an_event() {
    let mut sim = lobby_sim(&[(5, 6)]);
    sim.tick(press(0, Input::Down));
    assert_eq!(hops(&sim.events), vec![(Pos::new_coord(5, 6), Pos::new_coord(5, 7))]);

    // The hop lands on the tick after its last tick of moving, and a press that tick hops straight on: from moving
    // to moving, which comparing states tick to tick can't see.
    for _ in 0..MOVE_TICKS {
        sim.tick(PlayerInputs::default());
        assert!(sim.events.is_empty());
    }
    sim.tick(press(0, Input::Down));
    assert_eq!(hops(&sim.events), vec![(Pos::new_coord(5, 7), Pos::new_coord(5, 8))]);
}

#[test]
fn a_push_is_the_pushers_hop_and_the_pushed_players_push() {
    let mut sim = lobby_sim(&[(5, 6), (5, 7)]);
    sim.tick(press(0, Input::Down));
    assert_eq!(sim.events, vec![
        Event::Hop { player : PlayerId(0), from : Pos::new_coord(5, 6), to : Pos::new_coord(5, 7), pushing : Some(PlayerId(1)) },
        Event::Pushed { player : PlayerId(1), by : PlayerId(0), from : Pos::new_coord(5, 7), to : Pos::new_coord(5, 8) },
    ]);
}

#[test]
fn drowning_in_the_lobby_is_a_death_in_the_river() {
    let mut sim = lobby_sim(&[(12, 13)]);
    sim.tick(press(0, Input::Down));
    let mut deaths = Vec::new();
    for _ in 0..20 {
        sim.tick(PlayerInputs::default());
        for event in sim.events.iter() {
            if let Event::Death { player, cause } = event {
                deaths.push((*player, *cause));
            }
        }
    }
    assert_eq!(deaths, vec![(PlayerId(0), DeathCause::River)]);
    assert!(sim.state.get_player(PlayerId(0)).is_none());
}
