// Buttons pressed per device per tick, for scenes played in test mode (--test) or the live game (goto, play)
// and recordings (--record). Presses are injected where devices are read (input.rs), so joining and input
// buffering behave exactly as with a real keyboard or pad.
//
// A device is an index into input::JOIN_ORDER (arrows, wasd, pad0..pad3), which is also the controller
// number - 1 in scene files.

use crossy_multi_core::Input;

use crate::input::{InputDevice, JOIN_ORDER};

pub const BUTTON_UP: u8 = 1;
pub const BUTTON_LEFT: u8 = 2;
pub const BUTTON_DOWN: u8 = 4;
pub const BUTTON_RIGHT: u8 = 8;
pub const BUTTON_ACTION: u8 = 16;

pub const DEVICE_COUNT: usize = JOIN_ORDER.len();

// Index tick, then device.
static mut g_buttons: Vec<[u8; DEVICE_COUNT]> = Vec::new();
static mut g_tick: i64 = 0;

static mut g_recording: bool = false;
static mut g_recorded: Vec<[u8; DEVICE_COUNT]> = Vec::new();

pub fn set_tick(tick: i64) {
    unsafe {
        g_tick = tick;
    }
}

pub fn tick() -> i64 {
    unsafe { g_tick }
}

pub fn device_index(device: InputDevice) -> usize {
    for (i, d) in JOIN_ORDER.iter().enumerate() {
        if *d == device {
            return i;
        }
    }

    unreachable!()
}

pub fn add_buttons(device: usize, tick: i64, buttons: u8) {
    unsafe {
        let table = &mut *std::ptr::addr_of_mut!(g_buttons);
        add_to_table(table, device, tick, buttons);
    }
}

// Forgets every scripted press.
pub fn clear() {
    unsafe {
        (*std::ptr::addr_of_mut!(g_buttons)).clear();
    }
}

fn add_to_table(table: &mut Vec<[u8; DEVICE_COUNT]>, device: usize, tick: i64, buttons: u8) {
    let index = tick as usize;
    if table.len() <= index {
        table.resize(index + 1, [0; DEVICE_COUNT]);
    }
    table[index][device] |= buttons;
}

fn buttons_now(device: usize) -> u8 {
    unsafe {
        let table = &*std::ptr::addr_of!(g_buttons);
        let index = g_tick as usize;
        if g_tick < 0 || index >= table.len() {
            return 0;
        }
        table[index][device]
    }
}

// The direction a device reads this tick, if a direction is scripted. Two directions on one tick resolve
// in the same priority as the real device reads: left, right, up, down.
pub fn pressed(device: InputDevice) -> Option<Input> {
    let buttons = buttons_now(device_index(device));
    if buttons & BUTTON_LEFT != 0 {
        return Some(Input::Left);
    }
    if buttons & BUTTON_RIGHT != 0 {
        return Some(Input::Right);
    }
    if buttons & BUTTON_UP != 0 {
        return Some(Input::Up);
    }
    if buttons & BUTTON_DOWN != 0 {
        return Some(Input::Down);
    }

    None
}

// Any scripted button on any device this tick: the title screen's "press any key".
pub fn any_pressed() -> bool {
    for device in 0..DEVICE_COUNT {
        if buttons_now(device) != 0 {
            return true;
        }
    }

    false
}

pub fn input_to_button(input: Input) -> u8 {
    match input {
        Input::None => 0,
        Input::Up => BUTTON_UP,
        Input::Left => BUTTON_LEFT,
        Input::Down => BUTTON_DOWN,
        Input::Right => BUTTON_RIGHT,
    }
}

pub fn start_recording() {
    unsafe {
        g_recording = true;
    }
}

// Called where real devices are read, with what they read this tick.
pub fn record(device: InputDevice, input: Input) {
    record_buttons(device_index(device), input_to_button(input));
}

pub fn record_buttons(device: usize, buttons: u8) {
    unsafe {
        if !g_recording || buttons == 0 {
            return;
        }
        let table = &mut *std::ptr::addr_of_mut!(g_recorded);
        add_to_table(table, device, g_tick, buttons);
    }
}

// Buttons recorded for one device, indexed by tick.
pub fn recorded(device: usize) -> Vec<u8> {
    let mut out = Vec::new();
    unsafe {
        let table = &*std::ptr::addr_of!(g_recorded);
        for row in table.iter() {
            out.push(row[device]);
        }
    }
    out
}

