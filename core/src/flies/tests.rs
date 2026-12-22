use super::*;
use crate::crossy_ruleset::GameConfig;
use crate::game::{GameState, PlayerInputs};
use crate::sim::Sim;
use crate::map::arena;

// The arena the tests play in (core/tests/arenas/test.txt; not ARENA_LAYOUT, which gets redrawn): a room 10 wide and 12
// tall (x 5 to 14, y 4 to 15), four pillars, the starts round the prize at (9, 10), and a river from row 17.
const TEST_ARENA : &str = include_str!("../../tests/arenas/test.txt");

// A map playing the test arena.
fn test_map() -> Map {
    let mut map = Map::new("flies_test");
    map.set_arena_layout(arena::read_text(TEST_ARENA).unwrap());
    map
}

// The config, at its defaults (the game registers it with the rest; here nothing has).
fn cfg() -> &'static FliesConfig {
    static INIT : std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| unsafe {
        g_flies_config = MaybeUninit::new(FliesConfig::default());
    });
    flies_config()
}

// Where parked flies sit (out of the way of every test): still, in three of the arena's corners.
const PARKED_FLIES : [(i32, i32); 3] = [(14, 5), (5, 15), (14, 15)];

// A game of flies with `players` toads (ids 0.., on the arena's starts by bucket), just started (the countdown over), with
// parked flies (so no new ones come).
fn flies_sim(players : u8) -> Sim {
    cfg();
    let mut state = GameState::new(GameConfig::default());
    for i in 0..players {
        state = state.add_player(PlayerId(i), Pos::new_coord(5 + i as i32 * 2, 8));
    }
    let mut sim = Sim::new(state, test_map());
    sim.state.rules_state.fst = start(&mut sim.state.player_states, &sim.map);
    let state = sim.state.clone();
    sim.set_state(&state);
    for _ in 0..(COUNTDOWN_TICKS + 1) {
        sim.tick(PlayerInputs::default());
    }
    assert!(matches!(sim.state.rules_state.fst, CrossyRulesetFST::Flies(_)), "{:?}", sim.state.rules_state.fst);
    let frame = sim.state.frame_id;
    for slot in 0..PARKED_FLIES.len() {
        let tile = CoordPos::new(PARKED_FLIES[slot].0, PARKED_FLIES[slot].1);
        flies_state_mut(&mut sim).flies[slot] = Some(Fly { pos : tile, to : tile, step_start : frame, next_step : u32::MAX });
    }
    sim
}

// A toad standing on (x, y) facing that way, with `score` flies eaten, their tongue in (growing from now).
fn place(sim : &mut Sim, id : u8, x : i32, y : i32, facing : Input, score : u16) {
    let frame = sim.state.frame_id;
    let player = sim.state.get_player_mut(PlayerId(id)).unwrap();
    player.reset_to_pos(Pos::new_coord(x, y));
    player.facing = facing;
    player.score = score;
    player.minigame = MinigameState::Flies(FliesPlayerState { tongue_start : frame, tongue_spent : false, retract : None, yank : None });
    let state = sim.state.clone();
    sim.set_state(&state);
}

fn press(id : u8, input : Input) -> PlayerInputs {
    let mut inputs = PlayerInputs::default();
    inputs.set(PlayerId(id), input);
    inputs
}

fn wait(sim : &mut Sim, ticks : u32) {
    for _ in 0..ticks {
        sim.tick(PlayerInputs::default());
    }
}

// Ticks until something's done moving.
fn settle(sim : &mut Sim) {
    wait(sim, 12);
}

fn flies_state(sim : &Sim) -> &FliesState {
    match &sim.state.rules_state.fst {
        CrossyRulesetFST::Flies(state) => state,
        other => panic!("not in a game of flies: {:?}", other),
    }
}

fn flies_state_mut(sim : &mut Sim) -> &mut FliesState {
    match &mut sim.state.rules_state.fst {
        CrossyRulesetFST::Flies(state) => state,
        other => panic!("not in a game of flies: {:?}", other),
    }
}

fn tile_of(sim : &Sim, id : u8) -> CoordPos {
    match sim.state.get_player(PlayerId(id)).unwrap().pos {
        Pos::Coord(pos) => pos,
        other => panic!("not on a tile: {:?}", other),
    }
}

fn standing(sim : &Sim, id : u8) -> bool {
    sim.state.get_player(PlayerId(id)).unwrap().move_state == MoveState::Stationary
}

fn tongue_of(sim : &Sim, id : u8) -> Vec<CoordPos> {
    let player = sim.state.get_player(PlayerId(id)).unwrap();
    let state = flies_state(sim);
    let tongue = tongue(player, sim.state.frame_id, state, &sim.state.player_states, &sim.map);
    tongue.tiles[..tongue.count].to_vec()
}

// Ticks up to `ticks`, until a Yanked event: it, if any.
fn wait_for_yank(sim : &mut Sim, ticks : u32) -> Option<Event> {
    for _ in 0..ticks {
        sim.tick(PlayerInputs::default());
        for event in sim.events.iter() {
            if let Event::Yanked { .. } = event {
                return Some(event.clone());
            }
        }
    }
    None
}

fn coord(x : i32, y : i32) -> CoordPos {
    CoordPos::new(x, y)
}

#[test]
fn the_arena_is_a_ten_by_twelve_room_with_four_pillars_and_a_river_below() {
    let mut map = test_map();
    map.generate_ahead(ARENA_ROUND_ID, 0);
    let mut open = 0;
    for y in -2..22 {
        for x in -2..22 {
            if !map.arena_blocked(coord(x, y)) {
                open += 1;
                let layout = map.arena_layout();
                assert!(x >= layout.left && x <= layout.right && y >= layout.top && y <= layout.bottom, "{:?}", (x, y));
            }
        }
    }
    assert_eq!(open, 10 * 12 - 4);
    for y in map.arena_layout().bottom + 2..=20 {
        assert!(matches!(map.get_row(ARENA_ROUND_ID, y).row_type, crate::map::RowType::LobbyRiver), "{}", y);
    }
    for (x, y) in [(7, 8), (11, 8), (7, 12), (11, 12)] {
        assert!(map.arena_blocked(coord(x, y)));
    }
    let layout = map.arena_layout();
    assert!(!map.arena_blocked(layout.golden_fly_start));
    for slot in 0..layout.start_count {
        assert!(!map.arena_blocked(layout.player_starts[slot].0), "start tile {:?}", layout.player_starts[slot]);
    }
}

#[test]
fn toads_start_on_their_tiles_facing_in_and_wait_out_the_countdown() {
    cfg();
    let mut state = GameState::new(GameConfig::default());
    for i in 0..3 {
        state = state.add_player(PlayerId(i), Pos::new_coord(5 + i as i32 * 2, 8));
    }
    let mut sim = Sim::new(state, test_map());
    sim.state.rules_state.fst = start(&mut sim.state.player_states, &sim.map);
    let state = sim.state.clone();
    sim.set_state(&state);
    for i in 0..3u8 {
        let (tile, facing) = sim.map.arena_layout().starts[i as usize];
        assert_eq!(tile_of(&sim, i), tile);
        assert_eq!(sim.state.get_player(PlayerId(i)).unwrap().facing, facing);
    }

    // Pressing in the countdown does nothing.
    sim.tick(press(0, Input::Down));
    settle(&mut sim);
    assert_eq!(tile_of(&sim, 0), sim.map.arena_layout().starts[0].0);
    assert!(matches!(sim.state.rules_state.fst, CrossyRulesetFST::FliesWarmup(_)));

    // The prize starts loose in the middle.
    wait(&mut sim, cfg().countdown_ticks);
    let prize = flies_state(&sim).prize;
    assert_eq!((prize.holder, prize.pos), (None, sim.map.arena_layout().prize));
}

#[test]
fn flies_appear_in_the_arena_away_from_the_toads_and_wander_a_tile_at_a_time() {
    let mut sim = flies_sim(4);
    flies_state_mut(&mut sim).flies = [None; MAX_FLIES];
    for _ in 0..600 {
        let before = flies_state(&sim).flies;
        sim.tick(PlayerInputs::default());
        let state = flies_state(&sim);
        for slot in 0..MAX_FLIES {
            let Some(fly) = state.flies[slot] else {
                continue;
            };
            assert!(!sim.map.arena_blocked(fly.to), "{:?}", fly);
            let manhattan = (fly.to.x - fly.pos.x).abs() + (fly.to.y - fly.pos.y).abs();
            assert!(manhattan <= 1, "a step is to a neighbour: {:?}", fly);
            if before[slot].is_none() {
                for (_, player) in sim.state.player_states.iter() {
                    let Pos::Coord(pos) = player.pos else { continue; };
                    assert!((pos.x - fly.to.x).abs() + (pos.y - fly.to.y).abs() >= cfg().spawn_min_distance);
                }
            }
        }
    }
}

#[test]
fn standing_still_grows_the_tongue_to_its_reach_and_moving_takes_it_in() {
    let mut sim = flies_sim(1);
    place(&mut sim, 0, 5, 14, Input::Up, 0);
    assert!(tongue_of(&sim, 0).is_empty());
    wait(&mut sim, cfg().tongue_step_ticks);
    assert_eq!(tongue_of(&sim, 0), vec![coord(5, 13)]);
    wait(&mut sim, cfg().tongue_step_ticks * 4);
    // base_reach with no flies eaten.
    assert_eq!(tongue_of(&sim, 0), vec![coord(5, 13), coord(5, 12)]);

    sim.tick(press(0, Input::Right));
    assert!(tongue_of(&sim, 0).is_empty());

    // Three flies eaten: five tiles (max_reach), and no further for more.
    for score in [3, 9] {
        place(&mut sim, 0, 5, 14, Input::Up, score);
        wait(&mut sim, cfg().tongue_step_ticks * 8);
        assert_eq!(tongue_of(&sim, 0), vec![coord(5, 13), coord(5, 12), coord(5, 11), coord(5, 10), coord(5, 9)]);
    }
}

#[test]
fn the_tongue_eats_flies() {
    let mut sim = flies_sim(1);
    place(&mut sim, 0, 5, 14, Input::Up, 0);
    let frame = sim.state.frame_id;
    flies_state_mut(&mut sim).flies[0] = Some(Fly { pos : coord(5, 12), to : coord(5, 12), step_start : frame, next_step : u32::MAX });
    let mut eaten = false;
    for _ in 0..cfg().tongue_step_ticks * 2 + 1 {
        sim.tick(PlayerInputs::default());
        for event in sim.events.iter() {
            if let Event::FlyCaught { player, pos } = event {
                assert_eq!((*player, *pos), (PlayerId(0), coord(5, 12)));
                eaten = true;
            }
        }
    }
    assert!(eaten);
    assert_eq!(sim.state.get_player(PlayerId(0)).unwrap().score, 1);
    assert_eq!(reach(sim.state.get_player(PlayerId(0)).unwrap(), &flies_state(&sim).prize), cfg().base_reach + 1);
}

#[test]
fn a_tongue_reaching_a_wall_yanks_the_toad_to_it() {
    let mut sim = flies_sim(1);
    // Four tiles from the left wall (x 4), reach five (a row below the prize).
    place(&mut sim, 0, 9, 11, Input::Left, 3);
    let yank = wait_for_yank(&mut sim, cfg().tongue_step_ticks * 5 + 1);
    assert_eq!(yank, Some(Event::Yanked { player : PlayerId(0), by : None, from : coord(9, 11), to : coord(5, 11) }));
    // In one move of yank_ticks (and the tick landing).
    wait(&mut sim, cfg().yank_ticks);
    assert!(!standing(&sim, 0));
    sim.tick(PlayerInputs::default());
    assert!(standing(&sim, 0));
    assert_eq!(tile_of(&sim, 0), coord(5, 11));

    // Right up against it: nothing to pull.
    let yank = wait_for_yank(&mut sim, 120);
    assert_eq!(yank, None);
    assert_eq!(tile_of(&sim, 0), coord(5, 11));
}

#[test]
fn a_tongue_reaching_a_toad_yanks_them_in_front() {
    let mut sim = flies_sim(2);
    place(&mut sim, 0, 5, 6, Input::Right, 2);
    place(&mut sim, 1, 9, 6, Input::Down, 0);
    let yank = wait_for_yank(&mut sim, cfg().tongue_step_ticks * 4 + 1);
    assert_eq!(yank, Some(Event::Yanked { player : PlayerId(1), by : Some(PlayerId(0)), from : coord(9, 6), to : coord(6, 6) }));
    settle(&mut sim);
    assert_eq!((tile_of(&sim, 0), tile_of(&sim, 1)), (coord(5, 6), coord(6, 6)));
    // The tongue went back in, and nothing's to be pulled from right in front.
    assert!(tongue_of(&sim, 0).is_empty());
}

#[test]
fn two_tongues_reaching_each_other_at_once_yank_both_to_the_middle() {
    let mut sim = flies_sim(2);
    place(&mut sim, 0, 5, 6, Input::Right, 2);
    place(&mut sim, 1, 9, 6, Input::Left, 2);
    wait(&mut sim, cfg().tongue_step_ticks * 4 + 1);
    settle(&mut sim);
    assert_eq!((tile_of(&sim, 0), tile_of(&sim, 1)), (coord(6, 6), coord(8, 6)));
}

#[test]
fn a_tongue_stops_short_of_a_toad_hopping() {
    let mut sim = flies_sim(2);
    place(&mut sim, 0, 5, 6, Input::Right, 2);
    place(&mut sim, 1, 9, 7, Input::Down, 0);
    wait(&mut sim, cfg().tongue_step_ticks * 4 - 2);
    // Player 1 hops up into the tongue's way as it reaches them: it stops short, and pulls once they've landed.
    sim.tick(press(1, Input::Up));
    sim.tick(PlayerInputs::default());
    assert_eq!(tongue_of(&sim, 0), vec![coord(6, 6), coord(7, 6), coord(8, 6)]);
    let yank = wait_for_yank(&mut sim, 20);
    assert_eq!(yank, Some(Event::Yanked { player : PlayerId(1), by : Some(PlayerId(0)), from : coord(9, 6), to : coord(6, 6) }));
}

#[test]
fn stepping_onto_the_loose_prize_takes_it_and_it_trails_behind() {
    let mut sim = flies_sim(1);
    place(&mut sim, 0, 9, 9, Input::Left, 0);
    sim.tick(press(0, Input::Down));
    let prize = flies_state(&sim).prize;
    assert_eq!((prize.holder, prize.pos), (Some(PlayerId(0)), coord(9, 9)));

    settle(&mut sim);
    sim.tick(press(0, Input::Right));
    assert_eq!(flies_state(&sim).prize.pos, coord(9, 10));
    settle(&mut sim);
    sim.tick(press(0, Input::Down));
    assert_eq!(flies_state(&sim).prize.pos, coord(10, 10));
}

#[test]
fn a_tongue_takes_the_prize_to_in_front_and_steals_it_once_the_grace_is_over() {
    let mut sim = flies_sim(2);
    place(&mut sim, 0, 9, 12, Input::Up, 0);
    place(&mut sim, 1, 13, 14, Input::Left, 0);
    let mut taken = None;
    for _ in 0..cfg().tongue_step_ticks * 2 + 1 {
        sim.tick(PlayerInputs::default());
        for event in sim.events.iter() {
            if let Event::PrizeTaken { .. } = event {
                taken = Some(event.clone());
            }
        }
    }
    assert_eq!(taken, Some(Event::PrizeTaken { player : PlayerId(0), from : None, pos : coord(9, 10) }));
    let prize = flies_state(&sim).prize;
    assert_eq!((prize.holder, prize.pos), (Some(PlayerId(0)), coord(9, 11)));

    // The holder's held to base_reach however many flies they've eaten.
    sim.state.get_player_mut(PlayerId(0)).unwrap().score = 3;
    assert_eq!(reach(sim.state.get_player(PlayerId(0)).unwrap(), &flies_state(&sim).prize), cfg().base_reach);

    // Player 1 two tiles off it the moment it's taken: their tongue's there before the grace is over, and takes it
    // once it is.
    place(&mut sim, 0, 8, 11, Input::Left, 0);
    place(&mut sim, 1, 9, 13, Input::Up, 0);
    flies_state_mut(&mut sim).prize.taken_at = sim.state.frame_id;
    wait(&mut sim, cfg().tongue_step_ticks * 2);
    assert_eq!(tongue_of(&sim, 1), vec![coord(9, 12), coord(9, 11)]);
    assert_eq!(flies_state(&sim).prize.holder, Some(PlayerId(0)));
    wait(&mut sim, cfg().prize_grace_ticks - cfg().tongue_step_ticks * 2);
    let prize = flies_state(&sim).prize;
    assert_eq!((prize.holder, prize.pos), (Some(PlayerId(1)), coord(9, 12)));
}

#[test]
fn whoever_holds_the_prize_when_the_time_is_up_wins() {
    let mut sim = flies_sim(2);
    flies_state_mut(&mut sim).prize.holder = Some(PlayerId(1));
    flies_state_mut(&mut sim).remaining_ticks = 0;
    sim.tick(PlayerInputs::default());
    let CrossyRulesetFST::FliesEnd(end) = &sim.state.rules_state.fst else {
        panic!("{:?}", sim.state.rules_state.fst);
    };
    assert_eq!(end.winner, Some(PlayerId(1)));

    // Then back to the lobby, scores gone.
    wait(&mut sim, cfg().end_ticks + 1);
    assert!(sim.state.rules_state.fst.in_lobby());
    for (_, player) in sim.state.player_states.iter() {
        assert_eq!((player.score, player.minigame), (0, MinigamePlayer::None));
    }
}

#[test]
fn nobody_holding_it_when_the_time_is_up_is_overtime_till_someone_takes_it() {
    let mut sim = flies_sim(2);
    place(&mut sim, 0, 9, 9, Input::Left, 0);
    flies_state_mut(&mut sim).remaining_ticks = 0;
    sim.tick(PlayerInputs::default());
    assert!(sim.events.contains(&Event::Overtime));
    assert!(flies_state(&sim).overtime);
    wait(&mut sim, 60);
    assert!(matches!(sim.state.rules_state.fst, CrossyRulesetFST::Flies(_)));

    sim.tick(press(0, Input::Down));
    let CrossyRulesetFST::FliesEnd(end) = &sim.state.rules_state.fst else {
        panic!("{:?}", sim.state.rules_state.fst);
    };
    assert_eq!(end.winner, Some(PlayerId(0)));
}

// A game of flies played by `players` bots to its end: the events of every tick, and the winner. The bots pause between
// hops as bots.ini's do (core's default bots don't: a holder that never stops is next to impossible to take the prize
// from).
fn bot_game(players : u8) -> (Vec<Event>, Option<PlayerId>) {
    use crate::bot::{Bot, BotParams, BotSearch, TickRange};
    let mut sim = flies_sim(players);
    flies_state_mut(&mut sim).flies = [None; MAX_FLIES];
    let mut bots = Vec::new();
    for i in 0..players {
        let mut params = BotParams::default();
        params.hop_gap = TickRange { min : 2, max : 30, n : 2 };
        bots.push(Bot::new(PlayerId(i), params));
    }
    let mut search = BotSearch::new();
    let mut events = Vec::new();
    for _ in 0..cfg().game_ticks + 600 {
        let mut inputs = PlayerInputs::default();
        for bot in bots.iter_mut() {
            let input = search.think(bot, &sim.state, &sim.map);
            inputs.set(bot.player_id, input);
        }
        sim.tick(inputs);
        events.extend(sim.events.iter().cloned());
        if let CrossyRulesetFST::FliesEnd(end) = &sim.state.rules_state.fst {
            return (events, end.winner);
        }
    }
    panic!("the game didn't end: {:?}", sim.state.rules_state.fst);
}

#[test]
fn bots_play_for_the_prize_and_eat_flies() {
    let (events, winner) = bot_game(4);
    let mut taken = 0;
    let mut stolen = 0;
    let mut eaten = 0;
    for event in events.iter() {
        match event {
            Event::PrizeTaken { from, .. } => {
                taken += 1;
                if from.is_some() {
                    stolen += 1;
                }
            }
            Event::FlyCaught { .. } => eaten += 1,
            _ => {}
        }
    }
    assert!(taken >= 1 && stolen >= 1, "taken {} stolen {}", taken, stolen);
    assert!(eaten >= 1, "eaten {}", eaten);
    assert!(winner.is_some());

    // The same again.
    let (again, again_winner) = bot_game(4);
    assert_eq!((events, winner), (again, again_winner));
}

#[test]
fn the_clock_ticks_each_second_down_to_one() {
    let mut sim = flies_sim(1);
    flies_state_mut(&mut sim).remaining_ticks = 3 * TICKS_PER_SECOND + 1;
    let mut clock = Vec::new();
    for _ in 0..4 * TICKS_PER_SECOND {
        sim.tick(PlayerInputs::default());
        for event in sim.events.iter() {
            if let Event::FliesClock { seconds_left } = event {
                clock.push(*seconds_left);
            }
        }
    }
    assert_eq!(clock, vec![3, 2, 1]);
}

#[test]
fn a_tongue_reaching_a_fly_eats_it_and_goes_back_in_without_reaching_past() {
    let mut sim = flies_sim(1);
    // Up from (5, 14): a fly two tiles off, the loose prize moved four off, reach five.
    place(&mut sim, 0, 5, 14, Input::Up, 3);
    let frame = sim.state.frame_id;
    flies_state_mut(&mut sim).flies[0] = Some(Fly { pos : coord(5, 12), to : coord(5, 12), step_start : frame, next_step : u32::MAX });
    flies_state_mut(&mut sim).prize.pos = coord(5, 10);
    let mut eaten = false;
    for _ in 0..cfg().tongue_step_ticks * 2 {
        assert!(tongue_of(&sim, 0).len() <= 2, "it doesn't reach past the fly");
        sim.tick(PlayerInputs::default());
        for event in sim.events.iter() {
            if let Event::FlyCaught { player, pos } = event {
                assert_eq!((*player, *pos), (PlayerId(0), coord(5, 12)));
                eaten = true;
            }
        }
    }
    // Eaten when the tongue reached it, two tiles' time in, and the tongue's back in.
    assert!(eaten);
    assert!(tongue_of(&sim, 0).is_empty());

    // It grows again from there (tongue_retract_at_max is off): three tiles' time on, it's three out, short of the
    // prize.
    wait(&mut sim, cfg().tongue_step_ticks * 3);
    assert_eq!(tongue_of(&sim, 0).len(), 3);
    assert_eq!(flies_state(&sim).prize.holder, None);
}

fn retract_of(sim : &Sim, id : u8) -> Option<Retract> {
    match &sim.state.get_player(PlayerId(id)).unwrap().minigame {
        MinigameState::Flies(flies_player) => flies_player.retract,
        _ => None,
    }
}

#[test]
fn a_tongue_going_back_in_is_kept_for_drawing_it_reeling_in_till_they_land() {
    let mut sim = flies_sim(1);
    // A fly two tiles up: caught, from two out, with it on.
    place(&mut sim, 0, 5, 14, Input::Up, 0);
    let frame = sim.state.frame_id;
    flies_state_mut(&mut sim).flies[0] = Some(Fly { pos : coord(5, 12), to : coord(5, 12), step_start : frame, next_step : u32::MAX });
    wait(&mut sim, cfg().tongue_step_ticks * 2);
    assert_eq!(retract_of(&sim, 0), Some(Retract { frame : frame + cfg().tongue_step_ticks * 2, tiles : 2, fly : true }));

    // Hopping away and landing: gone.
    sim.tick(press(0, Input::Right));
    settle(&mut sim);
    assert_eq!(retract_of(&sim, 0), None);
}
