use super::*;

// The tests' arena (core/tests/arenas/test.txt; ARENA_LAYOUT gets redrawn).
const TEST_ARENA : &str = include_str!("../../../tests/arenas/test.txt");

#[test]
fn the_arena_reads() {
    let layout = arena_layout();
    assert!(layout.left <= layout.right && layout.top <= layout.bottom);
    assert!(layout.start_count >= 2);
}

#[test]
fn a_picture_reads_as_its_room_pillars_starts_and_river() {
    let layout = read_text(TEST_ARENA).unwrap();
    assert_eq!((layout.left, layout.right, layout.top, layout.bottom), (5, 14, 4, 15));
    assert_eq!(layout.golden_fly_start, CoordPos::new(9, 10));
    let expected = [
        ((5, 6), Input::Down), ((13, 14), Input::Up), ((13, 6), Input::Down), ((5, 14), Input::Up),
        ((9, 6), Input::Down), ((9, 14), Input::Up), ((5, 10), Input::Right), ((13, 10), Input::Left),
    ];
    assert_eq!(layout.start_count, 8);
    for slot in 0..8 {
        let ((x, y), facing) = expected[slot];
        assert_eq!(layout.player_starts[slot], (CoordPos::new(x, y), facing), "start {}", slot + 1);
    }
    // Pillars are blocked, the floor round them isn't.
    for (x, y) in [(7, 8), (11, 8), (7, 12), (11, 12)] {
        assert!(layout.blocks[y] & (1 << x) != 0, "pillar {:?}", (x, y));
    }
    assert_eq!(layout.blocks[10] & (1 << 9), 0);
    for y in 0..ARENA_ROWS {
        assert_eq!(layout.river[y], y >= 17, "row {}", y);
    }
}

// A small picture: a 3 by 3 room, starts round the prize in the middle.
fn small() -> [&'static str; ARENA_ROWS] {
    let mut rows = ["####################"; ARENA_ROWS];
    rows[8] = "########1.2#########";
    rows[9] = "########3*.#########";
    rows[10] = "########.o4#########";
    rows[20] = "~~~~~~~~~~~~~~~~~~~~";
    rows
}

#[test]
fn starts_face_the_prize_the_longer_way_up_or_down_if_even() {
    let layout = read(&small());
    assert_eq!((layout.left, layout.right, layout.top, layout.bottom), (8, 10, 8, 10));
    assert_eq!(layout.golden_fly_start, CoordPos::new(9, 9));
    assert_eq!(layout.start_count, 4);
    assert_eq!(layout.player_starts[0], (CoordPos::new(8, 8), Input::Down));
    assert_eq!(layout.player_starts[1], (CoordPos::new(10, 8), Input::Down));
    assert_eq!(layout.player_starts[2], (CoordPos::new(8, 9), Input::Right));
    assert_eq!(layout.player_starts[3], (CoordPos::new(10, 10), Input::Up));
    assert!(layout.blocks[10] & (1 << 9) != 0, "the pillar");
    assert!(layout.river[20] && !layout.river[19]);
}

#[test]
#[should_panic]
fn a_river_row_is_all_river() {
    let mut rows = small();
    rows[19] = "~~~~~~~~~~~~~~~~~~~#";
    read(&rows);
}

#[test]
#[should_panic]
fn starts_go_in_order() {
    let mut rows = small();
    rows[10] = "########.o5#########";
    read(&rows);
}

#[test]
fn a_picture_in_text_leaves_out_comments_and_says_what_is_wrong() {
    // The test arena is a file with comments at the top.
    assert!(TEST_ARENA.starts_with("//"));
    assert!(read_text(TEST_ARENA).is_ok());

    let mut short = String::new();
    for row in small().iter().take(20) {
        short.push_str(row);
        short.push_str("\n");
    }
    assert_eq!(read_text(&short).err(), Some("an arena is 21 rows, this has 20".to_string()));

    let mut rows = small();
    rows[9] = "########3..#########";
    let mut text = String::new();
    for row in rows.iter() {
        text.push_str(row);
        text.push_str("\n");
    }
    assert_eq!(read_text(&text).err(), Some("an arena needs one prize (*), this has 0".to_string()));
}
