use super::*;
use crate::player::MoveState;
use crate::crossy_ruleset::GameConfig;
use crate::game::PlayerInputs;
use crate::timeline::Timeline;

// A timeline on seed `seed` with `bots` players, through the lobby (bypassed) and the warmup to the start of round
// 1. With minimum_players 1 a lone bot plays until it dies.
fn start_round(seed : &str, bots : u8) -> Timeline {
    let mut config = GameConfig::default();
    config.bypass_lobby = true;
    config.minimum_players = 1;

    let mut timeline = Timeline::from_seed(config, seed);
    for i in 0..bots {
        timeline.add_player(PlayerId(i + 1), Pos::new_coord(5 + i as i32 * 2, 10));
    }

    for _ in 0..2000 {
        if let CrossyRulesetFST::Round(_) = timeline.top_state().rules_state.fst {
            return timeline;
        }
        timeline.tick(None, TICK_INTERVAL_US);
    }

    panic!("Round never started");
}

#[derive(Debug, Default)]
struct BotRun {
    // Rows climbed from the start line at best.
    climbed : i32,
    died_at : Option<u32>,
    round_ended_at : Option<u32>,
    goals : u32,
    best : u32,
    no_moves : u32,
    follows : u32,
    mistakes : u32,
    max_expanded : u32,
    // Ticks from each time it was seen landing on safe ground, and on a road or river, to its next hop starting.
    safe_gaps : Vec<u32>,
    hazard_gaps : Vec<u32>,
    // Its nearest brush with a car where the rules look for one (centre to centre, tiles).
    nearest_car : f64,
}

// Plays `ticks` ticks of round 1 with every player a bot.
fn play(timeline : &mut Timeline, bot_count : u8, ticks : u32, params : &BotParams) -> Vec<BotRun> {
    let mut search = BotSearch::new();
    let mut bots = Vec::new();
    let mut runs = Vec::new();
    let mut start_y = Vec::new();
    for i in 0..bot_count {
        let id = PlayerId(i + 1);
        bots.push(Bot::new(id, *params));
        let mut run = BotRun::default();
        run.nearest_car = f64::MAX;
        runs.push(run);
        start_y.push(timeline.top_state().get_player(id).unwrap().pos.get_y_grid());
    }
    // When each bot was last seen landing (and whether on safe ground), and whether it was moving last tick.
    let mut landed : Vec<Option<(u32, bool)>> = Vec::new();
    let mut was_moving = Vec::new();
    for _ in 0..bot_count {
        landed.push(None);
        was_moving.push(false);
    }

    for tick in 1..=ticks {
        let mut inputs = PlayerInputs::new();
        for i in 0..bot_count as usize {
            let input = search.think(&mut bots[i], timeline.top_state(), &timeline.map);
            inputs.set(bots[i].player_id, input);

            let run = &mut runs[i];
            match search.last.outcome {
                ThinkOutcome::Goal => run.goals += 1,
                ThinkOutcome::Best => run.best += 1,
                ThinkOutcome::NoMoves => run.no_moves += 1,
                ThinkOutcome::FollowPlan | ThinkOutcome::Deferred | ThinkOutcome::Fidget => run.follows += 1,
                ThinkOutcome::Mistake => run.mistakes += 1,
                ThinkOutcome::Idle => {}
            }
            run.max_expanded = run.max_expanded.max(search.last.expanded);
        }

        timeline.tick(Some(inputs), TICK_INTERVAL_US);

        let top = timeline.top_state();
        let in_round_1 = top.rules_state.fst.get_round_id() == 1 && matches!(top.rules_state.fst, CrossyRulesetFST::Round(_) | CrossyRulesetFST::RoundCooldown(_));
        for i in 0..bot_count as usize {
            let id = bots[i].player_id;
            let run = &mut runs[i];
            if run.died_at.is_some() || run.round_ended_at.is_some() {
                continue;
            }
            if !in_round_1 {
                run.round_ended_at = Some(tick);
                continue;
            }
            if top.rules_state.fst.get_player_alive(id) != AliveState::Alive {
                run.died_at = Some(tick);
                continue;
            }
            let player = *top.get_player(id).unwrap();
            let y = player.pos.get_y_grid();
            run.climbed = run.climbed.max(start_y[i] - y);

            // Gaps: from landing (first seen standing after moving) to the next hop starting (pressed, not pushed).
            let moving = !player.can_move();
            if !moving && was_moving[i] {
                let hazard = matches!(timeline.map.get_row(1, y).row_type, RowType::Road(_) | RowType::River(_));
                landed[i] = Some((tick, !hazard));
            }
            if let MoveState::Moving(moving_state) = player.move_state {
                if !was_moving[i] && moving_state.push_info.pushed_by.is_none() {
                    if let Some((landed_tick, safe)) = landed[i] {
                        if safe {
                            run.safe_gaps.push(tick - landed_tick);
                        }
                        else {
                            run.hazard_gaps.push(tick - landed_tick);
                        }
                    }
                    landed[i] = None;
                }
            }
            was_moving[i] = moving;

            // Cars, where the rules look for them: the tile it's hopping to, else the tile it's on.
            let check = match (player.pos, player.move_state) {
                (Pos::Coord(_), MoveState::Moving(moving_state)) => moving_state.target,
                (pos, _) => pos,
            };
            if let Pos::Coord(coord) = check {
                if let Some(distance) = timeline.map.nearest_car_distance(top.time_us, 1, coord) {
                    run.nearest_car = run.nearest_car.min(distance);
                }
            }
        }
    }

    runs
}

// One bot climbs through the first features of a place scene's seed without dying.
fn assert_climbs(seed : &str, rows : i32, ticks : u32) {
    let mut timeline = start_round(seed, 1);
    let runs = play(&mut timeline, 1, ticks, &BotParams::default());
    let run = &runs[0];
    println!("{} {:?}", seed, run);
    assert!(run.died_at.is_none(), "bot died on seed {}: {:?}", seed, run);
    assert!(run.climbed >= rows, "bot climbed only {} rows of {} on seed {}: {:?}", run.climbed, rows, seed, run);
}

#[test]
fn climbs_over_a_road() {
    assert_climbs("r2", 30, 1800);
}

#[test]
fn climbs_over_ice() {
    assert_climbs("r3", 30, 1800);
}

#[test]
fn climbs_over_rivers() {
    assert_climbs("r8", 30, 1800);
}

#[test]
fn climbs_over_a_river() {
    assert_climbs("rt10", 30, 1800);
}

// Not a check, a report: one bot for a minute on each of many seeds. cargo test --release survey -- --ignored --nocapture
#[test]
#[ignore]
fn survey() {
    let params = BotParams::default();
    let mut deaths = 0;
    let mut climbed = 0;
    for i in 0..30 {
        let seed = format!("survey{}", i);
        let mut timeline = start_round(&seed, 1);
        let runs = play(&mut timeline, 1, 3600, &params);
        let run = &runs[0];
        if run.died_at.is_some() {
            deaths += 1;
        }
        climbed += run.climbed;
        println!("{:10} climbed {:4} died {:?} goals {} best {} none {} follows {} max_expanded {}", seed, run.climbed, run.died_at, run.goals, run.best, run.no_moves, run.follows, run.max_expanded);
    }
    println!("deaths {} of 30, mean climbed {}", deaths, climbed / 30);
}

// Not a check, a report: how long thinks take. cargo test --release think_timing -- --ignored --nocapture
#[test]
#[ignore]
fn think_timing() {
    let params = BotParams::default();
    for seed in ["survey9", "survey25", "r3"] {
        let mut timeline = start_round(seed, 1);
        let mut search = BotSearch::new();
        let mut bot = Bot::new(PlayerId(1), params);
        let mut total = std::time::Duration::ZERO;
        let mut max = std::time::Duration::ZERO;
        let mut searches = 0;
        let mut follows = 0;
        let mut worst = ThinkStats::default();
        let mut edge_ticks = 0u64;
        for _ in 0..3600 {
            let start = std::time::Instant::now();
            let input = search.think(&mut bot, timeline.top_state(), &timeline.map);
            let took = start.elapsed();
            match search.last.outcome {
                ThinkOutcome::Idle => {}
                ThinkOutcome::FollowPlan | ThinkOutcome::Mistake | ThinkOutcome::Deferred | ThinkOutcome::Fidget => follows += 1,
                _ => {
                    searches += 1;
                    total += took;
                    edge_ticks += search.last.edge_ticks as u64;
                    if took > max {
                        max = took;
                        worst = search.last;
                    }
                }
            }
            let mut inputs = PlayerInputs::new();
            inputs.set(PlayerId(1), input);
            timeline.tick(Some(inputs), TICK_INTERVAL_US);
        }
        println!("{:10} searches {} (follows {}) mean {:?} max {:?} edge ticks per search {} | worst {:?}", seed, searches, follows, total / searches.max(1), max,
            edge_ticks / searches.max(1) as u64, worst);
    }
}

// Not a check, a report: four bots playing whole games (minimum players 2, so rounds end), polite and then
// aggressive and defensive. cargo test --release four_bots -- --ignored --nocapture
#[test]
#[ignore]
fn four_bots() {
    four_bots_with("polite", &BotParams::default());
    let mut params = BotParams::default();
    params.kill_reward = 100 * SCORE_PER_TICK;
    params.push_cost = 20 * SCORE_PER_TICK;
    params.threat_per_tick = 2 * SCORE_PER_TICK;
    params.threat_reach_per_tick = SCORE_PER_TICK / 2;
    four_bots_with("aggressive and defensive", &params);
}

fn four_bots_with(label : &str, params : &BotParams) {
    let mut config = GameConfig::default();
    config.bypass_lobby = true;

    let mut timeline = Timeline::from_seed(config, "four_bots");
    let mut bots = Vec::new();
    for i in 0..4u8 {
        let id = PlayerId(i + 1);
        timeline.add_player(id, Pos::new_coord(5 + i as i32 * 2, 10));
        bots.push(Bot::new(id, *params));
    }
    let mut search = BotSearch::new();

    let mut last_alive = [true; 4];
    let mut last_round = 0;
    let mut rounds = 0;
    let mut round_ticks = 0;
    let mut round_start = 0;
    let mut pushed_deaths = 0;
    let mut other_deaths = 0;
    let mut last_pushed = [0u32; 4];
    for tick in 0..20000u32 {
        let mut inputs = PlayerInputs::new();
        for bot in bots.iter_mut() {
            let input = search.think(bot, timeline.top_state(), &timeline.map);
            inputs.set(bot.player_id, input);
        }
        timeline.tick(Some(inputs), TICK_INTERVAL_US);

        let top = timeline.top_state();
        let fst = &top.rules_state.fst;
        if fst.get_round_id() != last_round {
            if last_round != 0 {
                rounds += 1;
                round_ticks += tick - round_start;
            }
            last_round = fst.get_round_id();
            round_start = tick;
            last_alive = [true; 4];
        }
        if let CrossyRulesetFST::Round(_) | CrossyRulesetFST::RoundCooldown(_) = fst {
            for i in 0..4 {
                let id = PlayerId(i as u8 + 1);
                let alive = fst.get_player_alive(id) == AliveState::Alive;
                if top.get_player(id).unwrap().is_being_pushed() {
                    last_pushed[i] = tick;
                }
                if last_alive[i] && !alive {
                    if last_pushed[i] + 15 >= tick && last_pushed[i] > 0 {
                        pushed_deaths += 1;
                    }
                    else {
                        other_deaths += 1;
                    }
                }
                last_alive[i] = alive;
            }
        }
        if let CrossyRulesetFST::EndWinner(_) = fst {
            break;
        }
    }
    println!("{}: {} rounds, mean {} ticks; deaths pushed {}, other {}", label, rounds, round_ticks / rounds.max(1), pushed_deaths, other_deaths);
}

#[test]
#[ignore]
fn debug_four_bot_deaths() {
    let mut config = GameConfig::default();
    config.bypass_lobby = true;
    let mut timeline = Timeline::from_seed(config, "four_bots");
    let mut bots = Vec::new();
    for i in 0..4u8 {
        let id = PlayerId(i + 1);
        timeline.add_player(id, Pos::new_coord(5 + i as i32 * 2, 10));
        bots.push(Bot::new(id, BotParams::default()));
    }
    let mut search = BotSearch::new();
    let mut history : Vec<String> = Vec::new();
    let mut last_alive = [true; 4];
    for tick in 0..3300u32 {
        let mut inputs = PlayerInputs::new();
        let mut line = format!("t{}", tick);
        for bot in bots.iter_mut() {
            let input = search.think(bot, timeline.top_state(), &timeline.map);
            inputs.set(bot.player_id, input);
            if let Some(p) = timeline.top_state().get_player(bot.player_id) {
                let ms = match p.move_state { MoveState::Stationary => "still".to_string(), MoveState::Moving(m) => format!("->{:?} push {:?}/{:?}", m.target, m.push_info.pushing, m.push_info.pushed_by) };
                line += &format!(" | p{} {:?} {} in:{:?} {:?}", bot.player_id.0, p.pos, ms, input, search.last.outcome);
            }
        }
        history.push(line.replace("Coord(CoordPos { x: ", "(").replace(" }) ", ") ").replace("Lillipad(LillipadId { id: ", "L(").replace(", round_id: 1 })", ")"));
        timeline.tick(Some(inputs), TICK_INTERVAL_US);
        let fst = &timeline.top_state().rules_state.fst;
        if let CrossyRulesetFST::Round(_) | CrossyRulesetFST::RoundCooldown(_) = fst {
            for i in 0..4 {
                let alive = fst.get_player_alive(PlayerId(i as u8 + 1)) == AliveState::Alive;
                if last_alive[i] && !alive && tick < 800 {
                    println!("=== p{} died at t{}", i + 1, tick);
                    for h in &history[history.len() - 14..] {
                        println!("{}", h);
                    }
                }
                last_alive[i] = alive;
            }
        }
        else {
            last_alive = [true; 4];
        }
    }
}

fn one_bot(seed : &str, params : &BotParams, ticks : u32) -> BotRun {
    let mut timeline = start_round(seed, 1);
    let mut runs = play(&mut timeline, 1, ticks, params);
    runs.remove(0)
}

#[test]
fn waits_its_hop_gap_after_landing() {
    let mut params = BotParams::default();
    params.hop_gap = TickRange { min : 12, max : 12, n : 1 };
    params.hazard_hop_gap = TickRange { min : 4, max : 4, n : 1 };
    // Never hurrying, so every gap is waited out.
    params.hurry_cost = 1000 * SCORE_PER_TICK;
    for seed in ["r2", "r8"] {
        let run = one_bot(seed, &params, 1800);
        assert!(run.died_at.is_none(), "died on {}: {:?}", seed, run.died_at);
        assert!(run.climbed >= 20, "climbed only {} on {}", run.climbed, seed);
        // Seen landing on tick L, it presses on L + 12, so it's seen moving on L + 13.
        assert!(run.safe_gaps.len() > 5 && run.hazard_gaps.len() > 5);
        assert!(run.safe_gaps.iter().all(|gap| *gap >= 13), "safe gaps on {}: {:?}", seed, run.safe_gaps);
        assert!(run.hazard_gaps.iter().all(|gap| *gap >= 5), "hazard gaps on {}: {:?}", seed, run.hazard_gaps);
    }
}

#[test]
fn hesitates_on_safe_ground() {
    let mut params = BotParams::default();
    params.hesitate_chance = 1.0;
    params.hesitate = TickRange { min : 30, max : 30, n : 1 };
    params.hurry_cost = 1000 * SCORE_PER_TICK;
    let run = one_bot("r2", &params, 1800);
    assert!(run.died_at.is_none());
    assert!(run.safe_gaps.len() > 3);
    assert!(run.safe_gaps.iter().all(|gap| *gap >= 31), "safe gaps {:?}", run.safe_gaps);
    // Not on roads and rivers.
    assert!(run.hazard_gaps.iter().any(|gap| *gap < 31), "hazard gaps {:?}", run.hazard_gaps);
}

#[test]
fn leaves_room_for_cars() {
    let plain = one_bot("r2", &BotParams::default(), 1800);
    let mut params = BotParams::default();
    params.car_margin_tiles = 1.0;
    let careful = one_bot("r2", &params, 1800);
    assert!(careful.died_at.is_none());
    assert!(careful.climbed >= 20);
    assert!(careful.nearest_car >= CAR_KILL_DISTANCE + 1.0, "came within {} of a car", careful.nearest_car);
    assert!(plain.nearest_car < careful.nearest_car, "plain {} careful {}", plain.nearest_car, careful.nearest_car);
}

#[test]
fn mistakes_happen_and_can_kill() {
    let mut params = BotParams::default();
    params.mistake_chance = 0.5;
    params.mistake_max_ticks = 8;
    let mut mistakes = 0;
    let mut deaths = 0;
    for seed in ["r2", "r8", "rt10", "survey0", "survey1", "survey2"] {
        let run = one_bot(seed, &params, 1800);
        mistakes += run.mistakes;
        if run.died_at.is_some() {
            deaths += 1;
        }
    }
    assert!(mistakes > 10, "only {} mistakes", mistakes);
    assert!(deaths > 0, "{} mistakes but nobody died", mistakes);
}

// Not a check, a report: survey with some imperfections on, to see what they do to climbing and dying.
// cargo test --release survey_imperfect -- --ignored --nocapture
#[test]
#[ignore]
fn survey_imperfect() {
    let mut params = BotParams::default();
    params.hop_gap = TickRange { min : 2, max : 12, n : 2 };
    params.hazard_hop_gap = TickRange { min : 0, max : 4, n : 2 };
    params.hesitate_chance = 0.1;
    params.hesitate = TickRange { min : 20, max : 60, n : 2 };
    params.car_margin_tiles = 0.3;
    params.mistake_chance = 0.03;
    params.mistake_max_ticks = 6;
    let mut deaths = 0;
    let mut climbed = 0;
    for i in 0..30 {
        let seed = format!("survey{}", i);
        let run = one_bot(&seed, &params, 3600);
        if run.died_at.is_some() {
            deaths += 1;
        }
        climbed += run.climbed;
        println!("{:10} climbed {:4} died {:?} mistakes {}", seed, run.climbed, run.died_at, run.mistakes);
    }
    println!("deaths {} of 30, mean climbed {}", deaths, climbed / 30);
}

// Round 1 on rt10 (a river straight above the start line, row 11), with the bot (player 1) and an idle player 2 put
// where given.
fn bank_scene(bot_at : CoordPos, idle_at : CoordPos) -> Timeline {
    let mut timeline = start_round("rt10", 2);
    let state = timeline.top_state_mut_unsafe();
    state.get_player_mut(PlayerId(1)).unwrap().reset_to_pos(Pos::Coord(bot_at));
    state.get_player_mut(PlayerId(2)).unwrap().reset_to_pos(Pos::Coord(idle_at));
    timeline
}

// The tick the idle player 2 dies on, if they do within `ticks`, with player 1 a bot with `params`.
fn idle_dies(params : &BotParams, bot_at : CoordPos, ticks : u32) -> Option<u32> {
    let mut timeline = bank_scene(bot_at, CoordPos::new(9, 12));
    let mut search = BotSearch::new();
    let mut bot = Bot::new(PlayerId(1), *params);
    for tick in 1..=ticks {
        let mut inputs = PlayerInputs::new();
        inputs.set(PlayerId(1), search.think(&mut bot, timeline.top_state(), &timeline.map));
        timeline.tick(Some(inputs), TICK_INTERVAL_US);
        if timeline.top_state().rules_state.fst.get_player_alive(PlayerId(2)) != AliveState::Alive {
            return Some(tick);
        }
    }
    None
}

#[test]
fn aggressive_bot_pushes_someone_into_the_river() {
    let mut params = BotParams::default();
    params.kill_reward = 200 * SCORE_PER_TICK;

    // Straight behind them: pushes at once.
    let died = idle_dies(&params, CoordPos::new(9, 13), 300);
    assert!(died.is_some() && died.unwrap() < 15, "the idle player wasn't pushed in: {:?}", died);

    // Hunts: from two over and one down, it has to get behind them first.
    let died = idle_dies(&params, CoordPos::new(11, 14), 300);
    assert!(died.is_some() && died.unwrap() < 60, "the idle player wasn't hunted down: {:?}", died);

    // A polite bot goes round them.
    assert_eq!(idle_dies(&BotParams::default(), CoordPos::new(9, 13), 300), None);
}

// Ticks the bot spends on the bank tiles the idle player behind it could push it into the river from (x 8 to 10:
// from where they stand, or one hop away), before it's on the river.
fn ticks_in_reach(params : &BotParams) -> u32 {
    let mut timeline = bank_scene(CoordPos::new(9, 12), CoordPos::new(9, 13));
    let mut search = BotSearch::new();
    let mut bot = Bot::new(PlayerId(1), *params);
    let mut in_reach = 0;
    for _ in 0..600 {
        let player = *timeline.top_state().get_player(PlayerId(1)).unwrap();
        if let Pos::Coord(coord) = player.pos {
            if coord.y < 12 {
                break;
            }
            if coord.y == 12 && coord.x >= 8 && coord.x <= 10 {
                in_reach += 1;
            }
        }
        else {
            break;
        }

        let mut inputs = PlayerInputs::new();
        inputs.set(PlayerId(1), search.think(&mut bot, timeline.top_state(), &timeline.map));
        timeline.tick(Some(inputs), TICK_INTERVAL_US);
    }
    in_reach
}

#[test]
fn defensive_bot_keeps_out_of_reach() {
    let mut params = BotParams::default();
    // Waits before it hops on, so there's waiting to do somewhere.
    params.hop_gap = TickRange { min : 30, max : 30, n : 1 };
    params.hurry_cost = 1000 * SCORE_PER_TICK;
    let polite = ticks_in_reach(&params);
    params.threat_per_tick = 4 * SCORE_PER_TICK;
    params.threat_reach_per_tick = 2 * SCORE_PER_TICK;
    let defensive = ticks_in_reach(&params);
    println!("in reach: polite {} defensive {}", polite, defensive);
    assert!(defensive < polite, "polite {} defensive {}", polite, defensive);
}


// The values in windows/config/bots.ini when this was written.
fn ini_params() -> BotParams {
    let mut params = BotParams::default();
    params.hop_gap = TickRange { min : 2, max : 12, n : 2 };
    params.hazard_hop_gap = TickRange { min : 0, max : 4, n : 2 };
    params.hesitate_chance = 0.1;
    params.hesitate = TickRange { min : 20, max : 60, n : 2 };
    params.car_margin_tiles = 0.3;
    params.mistake_chance = 0.03;
    params.mistake_max_ticks = 6;
    params.kill_reward = 60 * SCORE_PER_TICK;
    params.threat_per_tick = SCORE_PER_TICK;
    params.threat_reach_per_tick = SCORE_PER_TICK / 4;
    params
}

// Not a check, a report: where bots' thinking time goes, as in the bots scene (three bots and an idle player 4).
// cargo test --release churn -- --ignored --nocapture
#[test]
#[ignore]
fn churn() {
    churn_with("bots.ini", &ini_params());
    let mut params = ini_params();
    params.kill_reward = 0;
    churn_with("no kill reward", &params);
    params.threat_per_tick = 0;
    params.threat_reach_per_tick = 0;
    churn_with("no kill reward or threats", &params);
    churn_with("defaults (perfect)", &BotParams::default());
}

fn churn_with(label : &str, params : &BotParams) {
    println!("{}:", label);
    let params = *params;
    let mut timeline = start_round("survey0", 4);
    let mut search = BotSearch::new();
    let mut bots = Vec::new();
    for i in 0..3u8 {
        bots.push(Bot::new(PlayerId(i + 1), params));
    }

    let ticks = 3000;
    let mut total = std::time::Duration::ZERO;
    let mut worst_tick = std::time::Duration::ZERO;
    let mut searches = 0;
    let mut reasons : Vec<(Replan, u32, std::time::Duration)> = Vec::new();
    for r in [Replan::NoPlan, Replan::Ended, Replan::NotWhereExpected, Replan::ScreenRose, Replan::OthersMoved] {
        reasons.push((r, 0, std::time::Duration::ZERO));
    }
    let mut field_builds = 0;
    let mut field_time = std::time::Duration::ZERO;
    let mut alive_ticks = 0;
    let mut goals = 0;
    let mut bests = 0;
    let mut plan_ticks = 0;
    let mut worst_search = std::time::Duration::ZERO;
    let mut worst_stats = ThinkStats::default();
    let mut ns_per_tick : Vec<f64> = Vec::new();
    for _ in 0..ticks {
        for bot in bots.iter() {
            if timeline.top_state().rules_state.fst.get_player_alive(bot.player_id) == AliveState::Alive {
                alive_ticks += 1;
            }
        }
        let mut inputs = PlayerInputs::new();
        let mut tick_time = std::time::Duration::ZERO;
        for bot in bots.iter_mut() {
            let start = std::time::Instant::now();
            let input = search.think(bot, timeline.top_state(), &timeline.map);
            let took = start.elapsed();
            tick_time += took;
            inputs.set(bot.player_id, input);
            if let Some(replan) = search.last.replan {
                searches += 1;
                for entry in reasons.iter_mut() {
                    if entry.0 == replan {
                        entry.1 += 1;
                        entry.2 += took;
                    }
                }
                if search.last.field_built {
                    field_builds += 1;
                    field_time += took;
                }
                match search.last.outcome {
                    ThinkOutcome::Goal => goals += 1,
                    ThinkOutcome::Best => bests += 1,
                    _ => {}
                }
                plan_ticks += search.last.chosen_t;
                let stepped = search.last.edge_ticks + search.last.stand_ticks;
                if stepped > 1000 {
                    ns_per_tick.push(took.as_nanos() as f64 / stepped as f64);
                }
                if took > worst_search {
                    worst_search = took;
                    worst_stats = search.last;
                }
            }
        }
        total += tick_time;
        worst_tick = worst_tick.max(tick_time);
        timeline.tick(Some(inputs), TICK_INTERVAL_US);
    }

    println!("{} ticks: mean {:?} a tick, worst {:?}; {} searches ({:.1} a second)", ticks, total / ticks, worst_tick, searches, searches as f64 * 60.0 / ticks as f64);
    for (reason, count, time) in reasons {
        println!("  {:?}: {} searches, mean {:?}", reason, count, time / count.max(1));
    }
    println!("  field built in {} of them (mean search then {:?})", field_builds, field_time / field_builds.max(1));
    println!("  worst search {:?}: {:?}", worst_search, worst_stats);
    ns_per_tick.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if !ns_per_tick.is_empty() {
        let n = ns_per_tick.len();
        println!("  ns a stepped tick (searches over 1000 ticks): min {:.0} median {:.0} 90% {:.0} max {:.0}", ns_per_tick[0], ns_per_tick[n / 2], ns_per_tick[n * 9 / 10], ns_per_tick[n - 1]);
    }
    println!("  {:.1} searches per bot second alive ({} bot ticks); goals {} best {}; mean plan {} ticks", searches as f64 * 60.0 / alive_ticks.max(1) as f64, alive_ticks, goals, bests, plan_ticks / searches.max(1) as i32);
}

// Not a check, a report: the cost of a simulated tick in searches, for one bot alone and with idle players around.
// cargo test --release tick_cost -- --ignored --nocapture
#[test]
#[ignore]
fn tick_cost() {
    for players in [1u8, 4] {
        let mut timeline = start_round("survey0", players);
        let mut search = BotSearch::new();
        let mut bot = Bot::new(PlayerId(1), BotParams::default());
        let mut time = std::time::Duration::ZERO;
        let mut ticks = 0u64;
        for _ in 0..1800 {
            let start = std::time::Instant::now();
            let input = search.think(&mut bot, timeline.top_state(), &timeline.map);
            let took = start.elapsed();
            if search.last.replan.is_some() {
                time += took;
                ticks += (search.last.edge_ticks + search.last.stand_ticks) as u64;
            }
            let mut inputs = PlayerInputs::new();
            inputs.set(PlayerId(1), input);
            timeline.tick(Some(inputs), TICK_INTERVAL_US);
        }
        println!("{} players: {} ticks searched in {:?}: {:.0}ns a tick", players, ticks, time, time.as_nanos() as f64 / ticks.max(1) as f64);
    }
}

// Not a check, a report: what building the distance field costs. cargo test --release field_cost -- --ignored --nocapture
#[test]
#[ignore]
fn field_cost() {
    let mut timeline = start_round("survey9", 1);
    timeline.map.generate_ahead(1, -100);
    let mut search = BotSearch::new();
    let state = timeline.top_state();
    let start = std::time::Instant::now();
    let mut builds = 0;
    for screen_y in (-60..0).rev() {
        search.field.built_for = None;
        search.field.build(&timeline.map, &state.rules_state, state.time_us, screen_y - FIELD_ROWS_ABOVE_SCREEN, 48);
        builds += 1;
    }
    println!("field build: {:?} each", start.elapsed() / builds);

    // How many sweeps relaxing takes.
    search.field.built_for = None;
    search.field.build(&timeline.map, &state.rules_state, state.time_us, -30 - FIELD_ROWS_ABOVE_SCREEN, 48);
    let tiles = 48 * FIELD_COLS;
    let mut sweeps = 0;
    loop {
        let mut changed = false;
        for i in 0..tiles {
            changed |= search.field.relax(i);
        }
        sweeps += 1;
        if !changed || sweeps > 500 {
            break;
        }
    }
    println!("extra sweeps after build: {}", sweeps);
}

// Two bots through the countdown before round 1: how many hops each made, and every tile they stood on.
fn countdown(params : &BotParams) -> (Vec<u32>, Vec<CoordPos>) {
    let mut config = GameConfig::default();
    config.bypass_lobby = true;
    let mut timeline = Timeline::from_seed(config, "r2");
    let mut bots = Vec::new();
    for i in 0..2u8 {
        timeline.add_player(PlayerId(i + 1), Pos::new_coord(5 + i as i32 * 2, 10));
        bots.push(Bot::new(PlayerId(i + 1), *params));
    }
    for _ in 0..2000 {
        if let CrossyRulesetFST::RoundWarmup(_) = timeline.top_state().rules_state.fst {
            break;
        }
        timeline.tick(None, TICK_INTERVAL_US);
    }

    let mut search = BotSearch::new();
    let mut hops = vec![0u32; 2];
    let mut tiles = Vec::new();
    while let CrossyRulesetFST::RoundWarmup(_) = timeline.top_state().rules_state.fst {
        let mut inputs = PlayerInputs::new();
        for (i, bot) in bots.iter_mut().enumerate() {
            let input = search.think(bot, timeline.top_state(), &timeline.map);
            if input != Input::None {
                hops[i] += 1;
            }
            inputs.set(bot.player_id, input);
        }
        timeline.tick(Some(inputs), TICK_INTERVAL_US);
        for bot in bots.iter() {
            if let Pos::Coord(coord) = timeline.top_state().get_player(bot.player_id).unwrap().pos {
                tiles.push(coord);
            }
        }
    }
    (hops, tiles)
}

#[test]
fn fidgets_in_the_countdown() {
    let mut params = BotParams::default();
    params.fidget_chance = 0.05;
    let (hops, tiles) = countdown(&params);
    assert!(hops.iter().all(|h| *h >= 3), "hops {:?}", hops);
    // In the pen: below the starting barrier (row 12), inside the stands' walls.
    assert!(tiles.iter().all(|t| t.y > 12 && t.y < 20 && t.x > 6 && t.x < 13), "left the pen: {:?}", tiles);

    // Off by default.
    let (hops, _) = countdown(&BotParams::default());
    assert_eq!(hops, vec![0, 0]);
}

