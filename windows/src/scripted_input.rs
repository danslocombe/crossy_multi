// Scripted presses for agents and repeatable captures (--input-file).
// Presses are injected where devices are read (input.rs), so joining and input buffering
// behave exactly as with a real keyboard or pad.
//
// Format, one per line, frames are main loop frames starting at 1:
//   press <device> <dir> <frame>
//   repeat <device> <dir> <first_frame> <every> <count>
// devices: arrows, wasd, pad0..pad3   dirs: up, down, left, right
// '#' starts a comment line.

use crossy_multi_core::Input;

use crate::input::InputDevice;

struct ScriptedPress {
    device: InputDevice,
    input: Input,
    frame: i64,
}

static mut g_presses: Vec<ScriptedPress> = Vec::new();
static mut g_frame: i64 = 0;

pub fn load(path: &str) -> Result<usize, String> {
    let contents = match std::fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(e) => return Err(format!("Could not read input script '{}': {}", path, e)),
    };

    let mut presses = Vec::new();
    for (line_index, raw_line) in contents.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let parts: Vec<&str> = line.split_whitespace().collect();
        let ok = match parts.as_slice() {
            ["press", device, dir, frame] => {
                match (InputDevice::parse(device), parse_dir(dir), frame.parse::<i64>()) {
                    (Some(device), Some(input), Ok(frame)) => {
                        presses.push(ScriptedPress { device, input, frame });
                        true
                    },
                    _ => false,
                }
            },
            ["repeat", device, dir, first, every, count] => {
                match (InputDevice::parse(device), parse_dir(dir), first.parse::<i64>(), every.parse::<i64>(), count.parse::<i64>()) {
                    (Some(device), Some(input), Ok(first), Ok(every), Ok(count)) if every > 0 => {
                        for i in 0..count {
                            presses.push(ScriptedPress { device, input, frame: first + i * every });
                        }
                        true
                    },
                    _ => false,
                }
            },
            _ => false,
        };

        if !ok {
            return Err(format!("{}:{}: could not parse '{}'", path, line_index + 1, line));
        }
    }

    let count = presses.len();
    unsafe {
        g_presses = presses;
    }

    Ok(count)
}

pub fn set_frame(frame: i64) {
    unsafe {
        g_frame = frame;
    }
}

// The scripted press for this device this frame, if any.
pub fn pressed(device: InputDevice) -> Option<Input> {
    unsafe {
        for press in (*std::ptr::addr_of!(g_presses)).iter() {
            if press.frame == g_frame && press.device == device {
                return Some(press.input);
            }
        }
    }

    None
}

fn parse_dir(s: &str) -> Option<Input> {
    if s.eq_ignore_ascii_case("up") {
        return Some(Input::Up);
    }
    if s.eq_ignore_ascii_case("down") {
        return Some(Input::Down);
    }
    if s.eq_ignore_ascii_case("left") {
        return Some(Input::Left);
    }
    if s.eq_ignore_ascii_case("right") {
        return Some(Input::Right);
    }

    None
}
