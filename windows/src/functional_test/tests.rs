use super::*;

const UP: u8 = scripted_input::BUTTON_UP;
const LEFT: u8 = scripted_input::BUTTON_LEFT;
const DOWN: u8 = scripted_input::BUTTON_DOWN;
const ACTION: u8 = scripted_input::BUTTON_ACTION;

// The example from the spec: tick 1 left; ticks 2-11 idle; tick 12 left and down; tick 13 action.
#[test]
fn spec_example() {
    let presses = parse_track("a10as0x10").unwrap();
    assert_eq!(presses, vec![(1, LEFT), (12, LEFT | DOWN), (13, ACTION)]);
}

#[test]
fn spaces_are_optional() {
    assert_eq!(parse_track("a10 as0 x10").unwrap(), parse_track("a10as0x10").unwrap());
}

#[test]
fn leading_number_is_a_wait() {
    assert_eq!(parse_track("9w8w").unwrap(), vec![(10, UP), (19, UP)]);
}

#[test]
fn wait_defaults_to_zero() {
    assert_eq!(parse_track("w w w").unwrap(), vec![(1, UP), (2, UP), (3, UP)]);
    assert_eq!(parse_track("w0w0w0").unwrap(), vec![(1, UP), (2, UP), (3, UP)]);
}

#[test]
fn empty_track_presses_nothing() {
    assert_eq!(parse_track("").unwrap(), vec![]);
    assert_eq!(parse_track("   ").unwrap(), vec![]);
}

#[test]
fn unknown_characters_are_errors() {
    assert!(parse_track("w8q").is_err());
    assert!(parse_track("W8").is_err());
    assert!(parse_track("w-1").is_err());
}

fn buttons_from(presses: &[(i64, u8)]) -> Vec<u8> {
    let mut buttons = Vec::new();
    for (tick, b) in presses {
        let index = *tick as usize;
        if buttons.len() <= index {
            buttons.resize(index + 1, 0);
        }
        buttons[index] |= *b;
    }
    buttons
}

#[test]
fn encode_round_trips() {
    for track in ["a10as0x10", "9w8w8w", "w0w0w0", "", "100x", "wasdx"] {
        let presses = parse_track(track).unwrap();
        let encoded = encode_track(&buttons_from(&presses));
        assert_eq!(parse_track(&encoded).unwrap(), presses, "track '{}' encoded as '{}'", track, encoded);
    }
}

#[test]
fn encode_is_readable() {
    let presses = parse_track("9w8w8w").unwrap();
    assert_eq!(encode_track(&buttons_from(&presses)), "9 w8 w8 w");
}
