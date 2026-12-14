use super::*;
use crate::events::{DeathCause, Event};
use crate::player::MOVE_TICKS;
use crate::crossy_ruleset::{CrossyRulesetFST, OutfitSwitcher, MAX_OUTFIT_SWITCHERS};
use crate::skin::PlayerSkin;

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

fn lobby_switchers(sim : &Sim) -> Vec<OutfitSwitcher> {
    let mut switchers = Vec::new();
    if let CrossyRulesetFST::Lobby { switchers : lobby, .. } = &sim.state.rules_state.fst {
        for switcher in lobby.iter() {
            if let Some(switcher) = switcher {
                switchers.push(*switcher);
            }
        }
    }
    switchers
}

#[test]
fn standing_on_an_outfit_switcher_takes_its_skin() {
    let mut sim = lobby_sim(&[(5, 6)]);
    let skin = if sim.state.get_player(PlayerId(0)).unwrap().skin == PlayerSkin::Duck { PlayerSkin::Mouse } else { PlayerSkin::Duck };
    if let CrossyRulesetFST::Lobby { switchers, .. } = &mut sim.state.rules_state.fst {
        switchers[2] = Some(OutfitSwitcher { pos : CoordPos::new(5, 7), skin });
    }

    sim.tick(press(0, Input::Down));
    let mut changed = Vec::new();
    for _ in 0..MOVE_TICKS + 1 {
        sim.tick(PlayerInputs::default());
        for event in sim.events.iter() {
            if let Event::SkinChanged { player, skin } = event {
                changed.push((*player, *skin));
            }
        }
    }
    assert_eq!(changed, vec![(PlayerId(0), skin)]);
    assert_eq!(sim.state.get_player(PlayerId(0)).unwrap().skin, skin);
    for switcher in lobby_switchers(&sim) {
        assert_ne!(switcher.pos, CoordPos::new(5, 7));
    }
}

#[test]
fn outfit_switchers_appear_on_free_tiles_with_skins_nobody_has() {
    let mut sim = lobby_sim(&[(5, 6), (9, 7)]);
    let mut seen = 0;
    for _ in 0..20000 {
        sim.tick(PlayerInputs::default());
        let switchers = lobby_switchers(&sim);
        assert!(switchers.len() <= MAX_OUTFIT_SWITCHERS);
        seen = seen.max(switchers.len());
        for (i, a) in switchers.iter().enumerate() {
            for (_, player) in sim.state.player_states.iter() {
                assert_ne!(player.skin, a.skin);
                assert_ne!(player.pos, Pos::Coord(a.pos));
            }
            for b in switchers[i + 1..].iter() {
                assert_ne!(a.skin, b.skin);
                assert_ne!(a.pos, b.pos);
            }
        }
    }
    assert_eq!(seen, MAX_OUTFIT_SWITCHERS);
}

#[test]
fn a_rounds_countdown_counts_its_last_three_seconds_then_goes() {
    let mut config = GameConfig::default();
    config.bypass_lobby = true;
    let mut state = GameState::new(config);
    state = state.add_player(PlayerId(0), Pos::new_coord(5, 6));
    state = state.add_player(PlayerId(1), Pos::new_coord(7, 6));
    let mut sim = Sim::new(state, Map::new(0));

    let mut seen = Vec::new();
    for _ in 0..2000 {
        sim.tick(PlayerInputs::default());
        for event in sim.events.iter() {
            match event {
                Event::RoundCountdown { round_id } => seen.push(format!("countdown {}", round_id)),
                Event::Countdown { seconds_left, .. } => seen.push(format!("{}", seconds_left)),
                Event::RoundStarted { round_id } => seen.push(format!("go {}", round_id)),
                _ => {}
            }
        }
        if !seen.is_empty() && seen.last().unwrap().starts_with("go") {
            break;
        }
    }
    assert_eq!(seen, vec!["countdown 1", "2", "1", "0", "go 1"]);
}
