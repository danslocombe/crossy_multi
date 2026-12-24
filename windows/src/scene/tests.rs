use crossy_multi_core::map::{Map, RowType};
use serde_json::json;

use super::*;

#[test]
fn tick_mark() {
    assert_eq!(parse_mark("go 1").unwrap(), Mark { name: "go".to_owned(), at: MarkAt::Tick(1) });
}

#[test]
fn event_marks() {
    assert_eq!(parse_mark("drown on death p1").unwrap(),
        Mark { name: "drown".to_owned(), at: MarkAt::Event { event: "death".to_owned(), controller: Some(1), nth: 1 } });
    assert_eq!(parse_mark("third on hop p2 3").unwrap(),
        Mark { name: "third".to_owned(), at: MarkAt::Event { event: "hop".to_owned(), controller: Some(2), nth: 3 } });
    assert_eq!(parse_mark("won on game_won").unwrap(),
        Mark { name: "won".to_owned(), at: MarkAt::Event { event: "game_won".to_owned(), controller: None, nth: 1 } });
}

#[test]
fn bad_marks() {
    assert!(parse_mark("").is_err());
    assert!(parse_mark("go").is_err());
    assert!(parse_mark("go 0").is_err());
    assert!(parse_mark("x on teleport p1").is_err());
    assert!(parse_mark("x at death p1").is_err());
    assert!(parse_mark("a+b 5").is_err());
    assert!(parse_mark("x on hop q1").is_err());
}

#[test]
fn captures() {
    assert_eq!(parse_capture("drown").unwrap(), CaptureSpec { text: "drown".to_owned(), mark: "drown".to_owned(), offset: 0 });
    assert_eq!(parse_capture("drown+8").unwrap(), CaptureSpec { text: "drown+8".to_owned(), mark: "drown".to_owned(), offset: 8 });
    assert!(parse_capture("+8").is_err());
    assert!(parse_capture("drown+").is_err());
    assert!(parse_capture("drown+-1").is_err());
}

#[test]
fn capture_lists_check_marks() {
    let marks = vec![parse_mark("go 1").unwrap(), parse_mark("drown on death p1").unwrap()];
    assert_eq!(parse_capture_list("go,drown+8", &marks).unwrap().len(), 2);
    assert_eq!(parse_capture_list("all", &marks).unwrap().len(), 2);
    assert!(parse_capture_list("go,nope", &marks).is_err());
}

#[test]
fn marks_land_on_their_events() {
    let marks = vec![
        parse_mark("go 3").unwrap(),
        parse_mark("second on hop p1 2").unwrap(),
        parse_mark("anyone on death").unwrap(),
    ];
    let mut tracker = MarkTracker::new(&marks);
    assert_eq!(tracker.ticks, vec![Some(3), None, None]);

    let landed = tracker.on_events(&marks, &[json!({ "tick": 10, "type": "hop", "controller": 1 }), json!({ "tick": 10, "type": "hop", "controller": 2 })]);
    assert!(landed.is_empty());
    let landed = tracker.on_events(&marks, &[json!({ "tick": 20, "type": "hop", "controller": 1 })]);
    assert_eq!(landed, vec![1]);
    tracker.on_events(&marks, &[json!({ "tick": 30, "type": "hop", "controller": 1 }), json!({ "tick": 30, "type": "death", "controller": 2 })]);
    assert_eq!(tracker.ticks, vec![Some(3), Some(20), Some(30)]);
}

#[test]
fn scene_file() {
    let scene = parse("test", "seed s\nticks 50\ncontrollers 2\nstart round\nmark go 1\np1 9w\np2\n").unwrap();
    assert_eq!(scene.seed, "s");
    assert_eq!(scene.start, StartMode::Round);
    assert_eq!(scene.tracks, vec![(1, vec![(10, crate::scripted_input::BUTTON_UP)]), (2, vec![])]);
    assert!(parse("test", "seed s\nticks 50\ncontrollers 1\nmark x on death p2\n").is_err());
    assert!(parse("test", "seed s\nticks 50\ncontrollers 1\nmark x 1\nmark x 2\n").is_err());
    assert!(parse("test", "seed s\nticks 5\ncontrollers 1\np1 9w\n").is_err());
}

#[test]
fn timed_commands() {
    let scene = parse("test", "seed s\nticks 50\ncontrollers 1\nat 20 lobby other_seed\nat 50 win\n").unwrap();
    assert_eq!(scene.timed_commands, vec![(20, "lobby other_seed".to_owned()), (50, "win".to_owned())]);
    assert!(scene.commands.is_empty());
    assert!(parse("test", "seed s\nticks 50\ncontrollers 1\nat 51 win\n").is_err());
    assert!(parse("test", "seed s\nticks 50\ncontrollers 1\nat 0 win\n").is_err());
    assert!(parse("test", "seed s\nticks 50\ncontrollers 1\nat 20\n").is_err());
    assert!(parse("test", "seed s\nticks 50\ncontrollers 1\nat win\n").is_err());
}

fn scene_path(name: &str) -> String {
    format!("{}/tests/scenes/{}.rtt", env!("CARGO_MANIFEST_DIR"), name)
}

#[test]
fn every_scene_parses() {
    let dir = format!("{}/tests/scenes", env!("CARGO_MANIFEST_DIR"));
    let mut count = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(std::ffi::OsStr::to_str) == Some("rtt") {
            load(&path.to_string_lossy()).unwrap();
            count += 1;
        }
    }
    assert!(count > 0, "no scenes in {}", dir);
}

// Place scenes are there for what round 1 starts with; regenerate the map and check it's still there.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Feature {
    River,
    Road,
    Ice,
    BlockStage,
}

// The start line is row 12 on round 1; the first screen goes up to row 0.
const FIRST_ROW_ABOVE_START: i32 = 11;

fn feature(row_type: &RowType) -> Option<Feature> {
    match row_type {
        RowType::River(_) => Some(Feature::River),
        RowType::Road(_) => Some(Feature::Road),
        RowType::IcyRow(_) => Some(Feature::Ice),
        RowType::BlockStage(_) => Some(Feature::BlockStage),
        _ => None,
    }
}

// Round 1's map, generated as the Timeline would at its start.
fn round_1_map(seed: &str) -> Map {
    let mut map = Map::new(seed);
    map.generate_ahead(1, 0);
    map
}

// The first river, road or ice going up from the start line on round 1's first screen, and its row.
fn first_feature(scene_name: &str) -> Option<(Feature, i32)> {
    let scene = load(&scene_path(scene_name)).unwrap();
    let map = round_1_map(&scene.seed);
    let mut y = FIRST_ROW_ABOVE_START;
    while y >= 0 {
        if let Some(f) = feature(&map.get_row(1, y).row_type) {
            return Some((f, y));
        }
        y -= 1;
    }
    None
}

#[test]
fn place_scenes_start_with_their_feature() {
    assert_eq!(first_feature("water"), Some((Feature::River, FIRST_ROW_ABOVE_START)));
    assert_eq!(first_feature("road"), Some((Feature::Road, FIRST_ROW_ABOVE_START)));
    let (ice, _) = first_feature("ice").unwrap();
    assert_eq!(ice, Feature::Ice);
    let (river, _) = first_feature("rivers").unwrap();
    assert_eq!(river, Feature::River);
}

#[test]
fn blocks_scene_has_a_stage_on_the_first_screen() {
    let scene = load(&scene_path("blocks")).unwrap();
    let mut map = Map::new(&scene.seed);
    map.generate_ahead_with_stages(1, 0, true);
    let mut y = FIRST_ROW_ABOVE_START;
    let mut found = None;
    while y >= 0 {
        if feature(&map.get_row(1, y).row_type) == Some(Feature::BlockStage) {
            found = Some(y);
            break;
        }
        y -= 1;
    }
    assert!(found.is_some(), "blocks (seed '{}') has no block stage on the first screen", scene.seed);
}

#[test]
fn rivers_has_two_rivers_on_the_first_screen() {
    let scene = load(&scene_path("rivers")).unwrap();
    let map = round_1_map(&scene.seed);
    let mut rivers = 0;
    let mut in_river = false;
    for y in 0..=FIRST_ROW_ABOVE_START {
        let is_river = feature(&map.get_row(1, y).row_type) == Some(Feature::River);
        if is_river && !in_river {
            rivers += 1;
        }
        in_river = is_river;
    }
    assert!(rivers >= 2, "rivers (seed '{}') has {} rivers on the first screen", scene.seed, rivers);
}
