use crossy_multi_core::map::{Map, RowType};

use super::GOTO_PLACES;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Feature {
    River,
    Road,
    Ice,
}

// The start line is row 12 on round 1; the first screen goes up to row 0.
const FIRST_ROW_ABOVE_START: i32 = 11;

fn feature(row_type: &RowType) -> Option<Feature> {
    match row_type {
        RowType::River(_) => Some(Feature::River),
        RowType::Road(_) => Some(Feature::Road),
        RowType::IcyRow(_) => Some(Feature::Ice),
        _ => None,
    }
}

// The first river, road or ice going up from the start line on round 1's first screen, and its row.
fn first_feature(seed: &str) -> Option<(Feature, i32)> {
    let map = Map::new(seed);
    let mut y = FIRST_ROW_ABOVE_START;
    while y >= 0 {
        if let Some(f) = feature(&map.get_row(1, y).row_type) {
            return Some((f, y));
        }
        y -= 1;
    }
    None
}

fn expected(name: &str) -> Feature {
    match name {
        "water" | "rivers" => Feature::River,
        "road" => Feature::Road,
        "ice" => Feature::Ice,
        _ => panic!("No expected feature for goto place '{}'; add one here", name),
    }
}

#[test]
fn goto_places_start_with_their_feature() {
    for place in GOTO_PLACES.iter() {
        let found = first_feature(place.seed);
        let mut found_feature = None;
        if let Some((f, _)) = found {
            found_feature = Some(f);
        }
        assert_eq!(found_feature, Some(expected(place.name)), "goto {} (seed '{}') starts with {:?}", place.name, place.seed, found);
    }
}

#[test]
fn goto_water_and_road_are_straight_above_the_start() {
    for name in ["water", "road"] {
        for place in GOTO_PLACES.iter() {
            if place.name == name {
                let found = first_feature(place.seed);
                assert_eq!(found, Some((expected(name), FIRST_ROW_ABOVE_START)), "goto {} (seed '{}')", name, place.seed);
            }
        }
    }
}

#[test]
fn goto_rivers_has_two_rivers_on_the_first_screen() {
    let mut seed = "";
    for place in GOTO_PLACES.iter() {
        if place.name == "rivers" {
            seed = place.seed;
        }
    }
    let map = Map::new(seed);
    let mut rivers = 0;
    let mut in_river = false;
    for y in 0..=FIRST_ROW_ABOVE_START {
        let is_river = feature(&map.get_row(1, y).row_type) == Some(Feature::River);
        if is_river && !in_river {
            rivers += 1;
        }
        in_river = is_river;
    }
    assert!(rivers >= 2, "goto rivers (seed '{}') has {} rivers on the first screen", seed, rivers);
}
