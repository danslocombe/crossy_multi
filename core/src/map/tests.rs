use super::*;

// Everything about the rows from y_top down to the bottom of the level, as text: their types and their cars and
// logs at a few times.
fn describe(map : &Map, round : u8, y_top : i32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut y = LEVEL_BOTTOM_Y;
    while y >= y_top {
        lines.push(format!("{} {:?}", y, map.get_row(round, y).row_type));
        for time_us in [0, 1_000_000, 37_000_000] {
            lines.push(format!("{} cars {:?}", y, map.get_cars_in_rows(round, time_us, y, y)));
            lines.push(format!("{} logs {:?}", y, map.get_lillipads_in_rows(round, time_us, y, y)));
        }
        y -= 1;
    }
    lines
}

// Generating is only done between ticks, as far ahead as the screen needs, so it mustn't matter how far each call
// goes: generating a round in one go or a row at a time gives the same map.
#[test]
fn generating_in_steps_gives_the_same_map() {
    let top = -300;

    for round in [1, 2] {
        let mut at_once = Map::new("generate_test");
        at_once.generate_ahead(round, top + GENERATE_AHEAD_ROWS);

        let mut in_steps = Map::new("generate_test");
        let mut screen_y = 0;
        while screen_y >= top + GENERATE_AHEAD_ROWS {
            in_steps.generate_ahead(round, screen_y);
            screen_y -= 1;
        }

        assert_eq!(describe(&at_once, round, top), describe(&in_steps, round, top));
    }
}

#[test]
fn generate_ahead_covers_the_rows_above_the_screen() {
    let mut map = Map::new("generate_test");
    map.generate_ahead(1, -10);
    assert!(map.try_map_row(1, -10 - GENERATE_AHEAD_ROWS).is_some());
    assert!(map.try_map_row(1, LEVEL_BOTTOM_Y).is_some());
    assert!(map.try_map_row(1, LEVEL_BOTTOM_Y + 1).is_none());
}

// Whether an ice section (rows y_top to y_bottom of round 1) can be crossed with the game's own moves: from any open
// tile on the row below it, standing still between moves, to the row above it. No other players; cars and logs at
// time 0 (they don't move anything on ice).
fn ice_section_crossable(map : &Map, y_top : i32, y_bottom : i32) -> bool {
    use crate::crossy_ruleset::{AliveState, CrossyRulesetFST, GameConfig, RoundState};
    use crate::player::{MoveState, PlayerState, StepContext};
    use crate::player_id_map::PlayerIdMap;
    use crate::{Input, PlayerId, Pos, ALL_INPUTS};

    let mut rules_state = RulesState::new(GameConfig::default());
    let mut alive_states = PlayerIdMap::new();
    alive_states.set(PlayerId(1), AliveState::Alive);
    rules_state.fst = CrossyRulesetFST::Round(RoundState {
        screen_y : 0,
        alive_states,
        win_counts : PlayerIdMap::new(),
        round_id : 1,
    });
    let others = PlayerIdMap::new();

    let entry_y = y_bottom + 1;
    let exit_y = y_top - 1;
    let mut seen : Vec<CoordPos> = Vec::new();
    let mut frontier : Vec<CoordPos> = Vec::new();
    for x in 0..SCREEN_SIZE {
        let pos = CoordPos::new(x, entry_y);
        if !map.solid(0, &rules_state, pos) {
            seen.push(pos);
            frontier.push(pos);
        }
    }

    while let Some(from) = frontier.pop() {
        for dir in ALL_INPUTS {
            let mut player = PlayerState { id : PlayerId(1), move_state : MoveState::Stationary, move_cooldown : 0, pos : Pos::Coord(from) };
            let mut input = dir;
            for t in 1..400u32 {
                let ctx = StepContext { time_us : t * 16_666, frame_id : t, rules_state : &rules_state, player_states : &others };
                player = player.step(&ctx, input, 16_666, map).0;
                input = Input::None;
                if player.can_move() {
                    break;
                }
            }
            if player.pos.get_y_grid() <= exit_y {
                return true;
            }
            if let Pos::Coord(to) = player.pos {
                if to.y >= exit_y && to.y <= entry_y && !seen.contains(&to) {
                    seen.push(to);
                    frontier.push(to);
                }
            }
        }
    }

    false
}

// The ice sections of round 1 of a seed's map, top row first, up to y_min.
fn ice_sections(map : &Map, y_min : i32) -> Vec<(i32, i32)> {
    let mut sections = Vec::new();
    let mut y = LEVEL_BOTTOM_Y;
    while y > y_min {
        if let RowType::IcyRow(_) = map.get_row(1, y).row_type {
            let y_bottom = y;
            while let RowType::IcyRow(_) = map.get_row(1, y - 1).row_type {
                y -= 1;
            }
            sections.push((y, y_bottom));
        }
        y -= 1;
    }
    sections
}

// The ice sections of round 1 on `seeds` seeds, up to 400 rows up, that can't be crossed.
fn uncrossable_ice(seeds : u32) -> (u32, Vec<(String, i32, i32)>) {
    let mut sections = 0;
    let mut stuck = Vec::new();
    for i in 0..seeds {
        let seed = format!("ice_audit{}", i);
        let mut map = Map::new(&seed);
        map.generate_ahead(1, -400);
        for (y_top, y_bottom) in ice_sections(&map, -400 + GENERATE_AHEAD_ROWS) {
            sections += 1;
            if !ice_section_crossable(&map, y_top, y_bottom) {
                stuck.push((seed.clone(), y_top, y_bottom));
            }
        }
    }
    (sections, stuck)
}

// Every ice section can be crossed: generation checks its puzzle against the walls of the rows around it, the right
// way up. (It used to check the puzzle upside down, ignoring those walls, and let sections stack: 7% couldn't be.)
#[test]
fn ice_sections_can_be_crossed() {
    let (sections, stuck) = uncrossable_ice(30);
    assert!(sections > 50, "only {} ice sections", sections);
    assert!(stuck.is_empty(), "{} of {} ice sections can't be crossed: {:?}", stuck.len(), sections, stuck);
}

// Not a check, a report: the same over many more seeds. cargo test --release ice_audit -- --ignored --nocapture
#[test]
#[ignore]
fn ice_audit() {
    let (sections, stuck) = uncrossable_ice(1000);
    println!("{} ice sections, {} can't be crossed ({:.1}%)", sections, stuck.len(), 100.0 * stuck.len() as f64 / sections.max(1) as f64);
    for (seed, y_top, y_bottom) in stuck.iter().take(10) {
        println!("  {} rows {} to {}", seed, y_top, y_bottom);
    }
}
