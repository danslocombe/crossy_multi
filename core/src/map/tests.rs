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
