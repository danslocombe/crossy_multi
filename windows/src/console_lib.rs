// Ported from Crunda's client_lib/src/console_lib.rs. Keep it close to that file so later changes port across;
// differences are marked "Road Toads:".

// Road Toads: std::ops::Range rather than the nightly std::range::Range.
use std::{io::{BufRead, Write}, ops::Range};

use crossy_multi_core::ring_buffer::RingBuffer;

use crate::{c_str_temp, lerp_color_rgba};


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineType {
    Empty,
    Big,
    Info,
    Error,
    UserEntered,
}

#[derive(Clone)]
pub struct ConsoleLine {
    t: i32,
    line_type: LineType,
    line: String,
}

#[derive(Debug, Clone, Copy)]
pub enum ConsoleMode {
    Quiet,
    Open((f32, bool)),
}

pub struct Console<T> {
    pub t: i32,
    lines: RingBuffer<ConsoleLine>,
    prompt: TextInputWithHistory,

    pub completions: Vec<String>,
    pub completion_id: Option<usize>,

    pub state: ConsoleMode,
    pub command_set: CommandSet<T>,
    pub history_file: Option<String>,

    flushed_to_t: i32,
    pub output_log_file: Option<String>,

    // Road Toads: log lines are stamped with seconds since startup (no chrono dependency).
    start_instant: std::time::Instant,
}

// Road Toads: black reads on the bright game background.
pub static mut g_console_big_text_color: raylib_sys::Color = crate::BLACK;

impl<T> Console<T> {
    pub fn new(command_set: CommandSet<T>) -> Self {
        Self {
            t: 0,
            lines: RingBuffer::new_with_value(128, ConsoleLine {
                t: 0,
                line_type: LineType::Empty,
                line: Default::default(),
            }),

            completions: Default::default(),
            completion_id: None,

            prompt: Default::default(),
            state: ConsoleMode::Quiet,
            command_set,
            history_file: None,

            flushed_to_t: -1,
            output_log_file: None,
            start_instant: std::time::Instant::now(),
        }
    }

    pub fn new_with_file(command_set: CommandSet<T>, history_filename: String) -> Self {
        println!("Loading console history from {}", history_filename);

        let mut prompt = TextInputWithHistory::default();

        if let Ok(file) = std::fs::File::open(&history_filename) {
            let buf_reader = std::io::BufReader::new(file);
            for line in buf_reader.lines() {
                if let Ok(line) = line {
                    // @Perf copy here, doesnt really matter tho
                    prompt.history.push(line.as_bytes().to_vec().into_boxed_slice());
                }
            }
        }
        else {
            println!("Could not open console history file");
        }

        Self {
            t: 0,
            lines: RingBuffer::new_with_value(128, ConsoleLine {
                t: 0,
                line_type: LineType::Empty,
                line: Default::default(),
            }),
            prompt,
            completions: Vec::default(),
            completion_id: None,
            state: ConsoleMode::Quiet,
            command_set,
            history_file: Some(history_filename),

            flushed_to_t: -1,
            output_log_file: None,
            start_instant: std::time::Instant::now(),
        }
    }

    pub fn write_with_type(&mut self, line: String, line_type: LineType) {
        if let LineType::Error = line_type {
            // @Hack
            // This is easier than actually outputting the correct control characters but will show up obviously in the console.
            eprintln!("🟥 {}", line);
        }
        else {
            println!("{}", line);
        }

        self.lines.push(ConsoleLine {
            t: self.t,
            line_type,
            line,
        })
    }

    pub fn toggle_open(&mut self) {
        match (&self.state) {
            ConsoleMode::Quiet => {
                self.state = ConsoleMode::Open((0.0, true));
            },
            ConsoleMode::Open((t, opening)) => {
                self.state = ConsoleMode::Open((*t, !opening));
            },
        }
    }

    pub fn eating_input(&self) -> bool {
        match (&self.state) {
            ConsoleMode::Quiet => {
                false
            },
            ConsoleMode::Open((_, opening)) => {
                *opening
            },
        }
    }

    pub fn tick(&mut self, client: &mut T, keys: &KeysForTextInput) {
        if (self.t == 0) {
            // @HACK
            // Loading into the game dumps a bunch of info into the console
            // that is not actually useful, so skip over the initial spiel for now.
            self.t += 1000;
        }
        self.t += 1;

        if let ConsoleMode::Open((mut t, opening)) = self.state {
            let k_open = 0.15;
            let k_close = 0.20;

            let start_len = self.prompt.input.str().len();
            self.prompt.tick(keys);
            if (crate::key_pressed(raylib_sys::KeyboardKey::KEY_ENTER)) {
                let mut command = self.prompt.input.str().to_owned();

                if let Some(completion_id) = self.completion_id &&
                    let Some((command_start, _)) = command.rsplit_once(' ')
                {
                    command = format!("{} {}", command_start, &self.completions[completion_id]);
                }

                if (self.prompt.input.current_state.buffer.len() > 0) {
                    let mut same_as_previous_in_history = false;
                    if let Some(prev_bytes) = self.prompt.history.last() &&
                        let Ok(prev) = std::str::from_utf8(prev_bytes) {
                        same_as_previous_in_history = command.eq_ignore_ascii_case(prev);
                    }

                    if (!same_as_previous_in_history) {
                        self.prompt.history.push(command.as_bytes().to_vec().into_boxed_slice());
                        if let Some(history_file) = self.history_file.as_ref() {
                            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(history_file) {
                                f.write(&self.prompt.input.current_state.buffer[0..]).unwrap();
                                f.write("\n".as_bytes()).unwrap();
                            }
                        }
                    }
                }

                self.prompt.history_cursor = None;
                self.write_with_type(format!("> {}", &command), LineType::UserEntered);

                if (!command.is_empty()) {
                    if let Err(e) = self.command_set.run(command, client) {
                        self.write_with_type(e, LineType::Error);
                    }
                    self.prompt.input.clear();
                }
            }

            if (keys.tab_pressed) {
                if self.completions.len() == 0 {
                    self.completion_id = None;
                }
                else {
                    if let Some(x) = self.completion_id {
                        self.completion_id = Some((x + 1) % self.completions.len());
                    }
                    else {
                        self.completion_id = Some(0);
                    }
                }
            }

            if (keys.char_pressed_count > 0 || (keys.control_down && keys.v_pressed)) {
                self.completions = self.command_set.get_completions(self.prompt.input.str());

            }

            if (self.prompt.input.str().len() != start_len) {
                self.completion_id = None;
            }

            if (opening) {
                t += k_open;
                if (t > 1.0) {
                    t = 1.0;
                }

                self.state = ConsoleMode::Open((t, opening));
            } else {
                t -= k_close;
                if (t < 0.0) {
                    self.state = ConsoleMode::Quiet;
                }
                else {
                    self.state = ConsoleMode::Open((t, opening));
                }
            }
        }
        else {
            // @TODO figure a way to inject this.
        }
    }

    pub fn flush(&mut self) {
        let Some(log_filename) = self.output_log_file.as_ref() else {
            return;
        };

        // @Perf could in theory just store a start and end offset.
        let mut to_write: Vec<&ConsoleLine> = Vec::new();

        let size = self.lines.size();
        // Note the weird range
        // We basically want to go in-order around the ring buffer
        // Starting from earliest push, ending at latest push (offset = 0)
        for i in 1..=size {
            let message = self.lines.get(i as i32);

            if (message.line_type == LineType::Empty || message.line.is_empty()) {
                continue;
            }

            if message.t > self.flushed_to_t {
                to_write.push(&message);
            }
        }

        self.flushed_to_t = self.t;

        // @Perf store handle to file, dont reopen
        if (to_write.len() == 0) {
            return;
        }

        let mut open_options = std::fs::OpenOptions::new();
        open_options.append(true);
        open_options.create(true);

        let Ok(mut file) = open_options.open(log_filename) else {
            self.write_with_type("Could not open log file to write".to_owned(), LineType::Error);
            return;
        };

        if (self.t == 1) {
            let Ok(_) = file.write("\n".as_bytes()) else {
                return;
            };
        }

        let seconds = self.start_instant.elapsed().as_secs_f32();

        for xs in to_write {
            let formatted = format!("[{:9.3}] {}\n", seconds, xs.line);
            let Ok(_) = file.write(formatted.as_bytes()) else {
                return;
            };
        }
    }

    pub fn draw(&mut self, debug_mode: bool) {
        let size = self.lines.size();
        match &self.state {
            ConsoleMode::Quiet => {
                if (!debug_mode) {
                    return;
                }

                let mut yy: i32 = 10;
                let xx: i32 = 20;
                let cutoff = self.t - 60 * 3;

                let mut count_to_draw = 0;

                // Do a preprocess pass to determine how many we are drawing and the offsets.
                for i in 0..size {
                    let offset = -(i as i32);
                    let message = self.lines.get(offset);
                    if (message.line_type == LineType::Empty || message.line.is_empty()) {
                        continue;
                    }

                    if (message.t > cutoff) {
                        count_to_draw += 1;
                    }
                    else {
                        break;
                    }
                }

                let max_messages = 24;
                let count_to_draw = count_to_draw.min(max_messages);

                let font_size = 18;
                let hspace = 4;
                yy += (font_size + hspace) * count_to_draw;

                for i in 0..size {
                    let offset = -(i as i32);
                    let message = self.lines.get(offset);
                    if (message.line_type == LineType::Empty || message.line.is_empty()) {
                        continue;
                    }

                    if (message.t <= cutoff) {
                        break;
                    }

                    let col = match (message.line_type) {
                        LineType::Info => crate::WHITE,
                        LineType::Big => crate::YELLOW,
                        LineType::UserEntered => crate::BEIGE,
                        LineType::Error => crate::RED,
                        _ => unreachable!(),
                    };

                    unsafe { raylib_sys::DrawText(crate::c_str_temp(&message.line), xx, yy, font_size, col) };
                    yy -= font_size + hspace;
                }
            },
            ConsoleMode::Open((open_t, _opening)) => unsafe {
                let tt = open_t * open_t;
                let bot_full = 0.3;

                let rect = raylib_sys::Rectangle{
                    x: 0.0,
                    y: 0.0,
                    width: raylib_sys::GetScreenWidth() as f32,
                    height: tt * bot_full * raylib_sys::GetScreenHeight() as f32,
                };

                let mut color = crate::DARKGREY;
                color.a = 200;

                raylib_sys::DrawRectangleRec(rect, color);

                let font_size = 20;
                let hspace = 8;
                let mut yy = rect.height as i32 - font_size - hspace;
                let xx: i32 = 20;

                self.prompt.draw("> ", xx, yy, font_size);
                {
                    let mut ac_yy = yy;
                    // Draw autocompletions
                    if let Some((core_string, rest)) = self.prompt.input.str().rsplit_once(' ') {
                        let core_length = raylib_sys::MeasureText(c_str_temp(&format!("> {} ", core_string)), font_size);
                        let ac_xx = xx + core_length;
                        for i in 0..self.completions.len() {
                            ac_yy += 20;
                            let completion_text = &self.completions[i];

                            if self.completion_id == Some(i) {
                                let c_txt = c_str_temp(completion_text);
                                let width = raylib_sys::MeasureText(c_txt, font_size);
                                raylib_sys::DrawRectangle(ac_xx, ac_yy, width, 20, crate::BROWN);
                            }

                            let text_col = crate::WHITE;
                            if let Some(start) = completion_text.find(rest) {
                                let range = Range::<usize> {
                                    start: start,
                                    end: start + rest.len(),
                                };
                                draw_text_highlight_range(completion_text, ac_xx, ac_yy, range, font_size, text_col, crate::SEA);
                            }
                            else
                            {
                                // Draw whole thing
                                let c_txt = c_str_temp(completion_text);
                                raylib_sys::DrawText(c_txt, ac_xx, ac_yy, font_size, text_col);
                            }
                        }
                    }
                }

                yy -= font_size + hspace;

                for i in 0..size {
                    let offset = -(i as i32);
                    let message = self.lines.get(offset);
                    if (message.line_type == LineType::Empty || message.line.is_empty()) {
                        continue;
                    }

                    let col = match (message.line_type) {
                        LineType::Info => crate::YELLOW,
                        LineType::Big => crate::ORANGE,
                        LineType::UserEntered => crate::WHITE,
                        LineType::Error => crate::PINK,
                        _ => unreachable!(),
                    };

                    raylib_sys::DrawText(crate::c_str_temp(&message.line), xx, yy, font_size, col);
                    yy -= font_size + hspace;
                }
            },
        }

        // Draw big text
        let cutoff = self.t - 60;
        for i in 0..size {
            let offset = -(i as i32);
            let message = self.lines.get(offset);
            if (message.line_type != LineType::Big || message.line.is_empty()) {
                continue;
            }

            if (message.t > cutoff) {
                let screen_width = unsafe { raylib_sys::GetScreenWidth() };
                let screen_height = unsafe { raylib_sys::GetScreenHeight() };
                let str = crate::c_str_temp(&message.line);
                let size = unsafe { raylib_sys::MeasureText(str, 28)};

                let yy: i32 = screen_height / 3;
                let xx: i32 = screen_width / 2 - size / 2;

                unsafe {
                    raylib_sys::DrawText(str, xx, yy, 28, g_console_big_text_color);
                }
            }
            else {
                // Nothing
            }

            break;
        }
    }
}

#[derive(Default)]
pub struct TextInput
{
    current_state: TextInputState,
    history: Vec<TextInputState>,
    pub t_since_last_keypress: i32,
}

#[derive(Default, Clone)]
pub struct TextInputState {
    buffer: Vec<u8>,
    input_cursor: usize,
}

impl TextInputState {
    pub fn from_slice(xs: &[u8]) -> Self {
        Self {
            buffer: xs.to_vec(),
            input_cursor: xs.len(),
        }
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
        self.input_cursor = 0;
    }

    pub fn reset(&mut self, xs: &str) {
        let bs = xs.as_bytes();
        self.buffer = bs.to_vec();
        self.input_cursor = bs.len();
    }

    pub fn peek(&self) -> Option<u8> {
        debug_assert!(self.input_cursor <= self.buffer.len());

        if self.input_cursor == 0 {
            return None;
        }

        Some(self.buffer[self.input_cursor - 1])
    }

    pub fn delete(&mut self) -> Option<u8> {
        debug_assert!(self.input_cursor <= self.buffer.len());

        if self.input_cursor == 0 {
            return None;
        }

        let ret = Some(self.buffer.remove(self.input_cursor - 1));
        self.input_cursor -= 1;
        ret
    }

    pub fn insert(&mut self, c: u8) {
        debug_assert!(self.input_cursor <= self.buffer.len());

        if self.input_cursor < self.buffer.len() {
            self.buffer.insert(self.input_cursor, c as u8);
            self.input_cursor += 1;
        }
        else {
            if self.buffer.len() < 255 {
                self.buffer.push(c as u8);
                self.input_cursor += 1;
            }
        }
    }

    pub fn str(&self) -> &str {
        std::str::from_utf8(&self.buffer[0..]).unwrap()
    }
}

impl TextInput {
    pub fn from_slice(xs: &[u8]) -> Self {
        Self {
            current_state: TextInputState::from_slice(xs),
            history: Default::default(),
            t_since_last_keypress: 0,
        }
    }

    pub fn clear(&mut self) {
        self.current_state.clear();
        self.history.clear();
        self.t_since_last_keypress = 0;
    }

    pub fn reset(&mut self, xs: &str) {
        self.current_state.reset(xs);
        self.history.clear();
        self.t_since_last_keypress = 0;
    }

    fn block_move_stop(c : u8) -> bool {
        c == b' ' || c == b'/' || c == b'\\' || c == b'|'
    }

    fn push_history(&mut self) {
        self.history.push(self.current_state.clone());
    }

    fn pop_history(&mut self) {
        if let Some(x) = self.history.pop() {
            self.current_state = x;
        }
    }

    pub fn tick(&mut self, key: &KeysForTextInput) {
        self.t_since_last_keypress += 1;

        for i in 0..key.char_pressed_count {
            self.t_since_last_keypress = 0;
            self.push_history();
            self.current_state.insert(key.chars_pressed[i] as u8);
        }

        let mut backspace_input = key.backspace_pressed;

        if (key.backspace_down_t > 20) {
            if (key.backspace_down_t % 2 == 0)
            {
                backspace_input = true;
            }
        }

        if (backspace_input) {
            self.t_since_last_keypress = 0;
            self.push_history();

            if (key.control_down) {
                // No utf8 here!
                while let Some(c) = self.current_state.delete() {
                    if Self::block_move_stop(c) {
                        break;
                    }
                }
            } else {
                _ = self.current_state.delete();
            }
        }

        let block_move = key.control_down;
        if (key.left_pressed) {
            while {
                // Always move at least one step
                self.current_state.input_cursor = self.current_state.input_cursor.saturating_sub(1);

                if (!block_move) {
                    false
                }
                else if let Some(c) = self.current_state.peek() {
                    let keep_going = !Self::block_move_stop(c);
                    keep_going
                }
                else {
                    // No more chars
                    false
                }
            } {}
        }

        if (key.right_pressed) {
            while {
                // Always move at least one step
                self.current_state.input_cursor = (self.current_state.input_cursor + 1).min(self.current_state.buffer.len());

                if (!block_move) {
                    false
                }
                else if self.current_state.input_cursor < self.current_state.buffer.len() && let Some(c) = self.current_state.peek() {
                    let keep_going = !Self::block_move_stop(c);
                    keep_going
                }
                else {
                    // No more chars
                    false
                }
            } {}
        }

        if (key.home_pressed) {
            self.current_state.input_cursor = 0;
        }

        if (key.end_pressed) {
            self.current_state.input_cursor = self.current_state.buffer.len();
        }

        if (key.control_down && key.z_pressed) {
            self.pop_history();
        }

        if (key.control_down && key.v_pressed) {
            self.paste_clipboard();
        }
    }

    // Printable ASCII only; newlines and anything else are dropped.
    fn paste_clipboard(&mut self) {
        let text = unsafe {
            let ptr = raylib_sys::GetClipboardText();
            if ptr.is_null() {
                return;
            }
            std::ffi::CStr::from_ptr(ptr).to_bytes().to_vec()
        };

        self.t_since_last_keypress = 0;
        self.push_history();
        for c in text {
            if c >= 32 && c <= 126 {
                self.current_state.insert(c);
            }
        }
    }

    pub fn str(&self) -> &str {
        self.current_state.str()
    }

    pub fn cursor_prefix(&self) -> &str {
        &self.current_state.str()[..self.current_state.input_cursor]
    }

    pub fn draw(&mut self, prefix: &str, x: i32, y: i32, font_size: i32, active: bool) {
        unsafe {
            // @Perf could prevent all these copies by pointing directly to the buffer
            // and doing the accounting to make sure theres always a null terminator, but its not worth it.
            let buffer_utf8 = self.current_state.str();
            let str = format!("{}{}", prefix, buffer_utf8);
            let c_str = crate::c_str_temp(&str);

            let text_col = if active {
                crate::WHITE
            }
            else {
                crate::GREY
            };

            raylib_sys::DrawText(c_str, x, y, font_size, text_col);

            // @Perf the format here is sad
            let up_to_cursor = &self.current_state.buffer[0..self.current_state.input_cursor];
            let buffer_utf8 = std::str::from_utf8(up_to_cursor).unwrap();
            let str = format!("{}{}", prefix, buffer_utf8);
            let c_up_to_cursor = crate::c_str_temp(&str);
            let up_to_cursor_len = raylib_sys::MeasureText(c_up_to_cursor, font_size);

            let cursor_col = if active {
                let cursor_col_lerp_t = 0.5 + 0.5 *
                    (self.t_since_last_keypress as f32 / 30.0).cos();
                lerp_color_rgba(crate::SEA, crate::WHITE, cursor_col_lerp_t)
            }
            else {
                crate::GREY
            };

            raylib_sys::DrawRectangleRec(raylib_sys::Rectangle {
                x: (x + up_to_cursor_len + 1) as f32,
                y: (y - 1) as f32,
                width: 4.,
                height: font_size as f32 + 2.0,
            }, cursor_col);
        }
    }
}

#[derive(Default)]
pub struct TextInputWithHistory {
    input : TextInput,

    // For now we are keeping all
    history: Vec<Box<[u8]>>,
    history_cursor: Option<i32>,
}

#[cfg(test)]
mod ui_text_tests {
    use super::*;

    #[test]
    fn cursor_prefix_tracks_the_insertion_point_and_reset() {
        let mut input = TextInput::from_slice(b"scenery");
        assert_eq!(input.cursor_prefix(), "scenery");
        input.current_state.input_cursor = 3;
        assert_eq!(input.cursor_prefix(), "sce");
        input.current_state.input_cursor = 0;
        assert_eq!(input.cursor_prefix(), "");
        input.reset("star");
        assert_eq!(input.cursor_prefix(), "star");
        input.clear();
        assert_eq!(input.cursor_prefix(), "");
    }
}

impl TextInputWithHistory {
    pub fn tick(&mut self, key: &KeysForTextInput) {
        self.input.tick(key);

        let up_pressed = crate::key_pressed(raylib_sys::KeyboardKey::KEY_UP)
            || (
                crate::key_down(raylib_sys::KeyboardKey::KEY_LEFT_CONTROL)
                &&
                crate::key_pressed(raylib_sys::KeyboardKey::KEY_P)
            );

        let down_pressed = crate::key_pressed(raylib_sys::KeyboardKey::KEY_DOWN)
            || (
                crate::key_down(raylib_sys::KeyboardKey::KEY_LEFT_CONTROL)
                &&
                crate::key_pressed(raylib_sys::KeyboardKey::KEY_N)
            );

        let mut navigated = false;

        if (up_pressed) {
            if self.history_cursor.is_none() {
                if self.history.len() > 0 {
                    self.history_cursor = Some(self.history.len() as i32 - 1);
                }
            }
            else {
                let mut hc = self.history_cursor.unwrap();
                hc = (hc - 1).max(0 as i32);
                self.history_cursor = Some(hc);
            }

            navigated = true;
        }

        if (down_pressed) {
            if let Some(hc) = self.history_cursor {
                let hc = (hc + 1).min(self.history.len() as i32 - 1);
                self.history_cursor = Some(hc);
            }

            navigated = true;
        }

        if (navigated)
        {
            if let Some(h) = self.history_cursor {
                self.input = TextInput::from_slice(&self.history[h as usize]);
            }
        }
    }

    pub fn draw(&mut self, prefix: &str, x: i32, y: i32, font_size: i32) {
        let active = true;
        self.input.draw(prefix, x, y, font_size, active);
    }
}

#[derive(Default)]
pub struct CommandSet<T> {
    pub commands: Vec<Command<T>>,
    pub autocomplete_handlers: Vec<AutocompleteHandler>,
}

impl<T> CommandSet<T> {
    pub fn run(&self, s: String, client: &mut T) -> Result<(), String> {
        let split: Vec<&str> = s.split(' ').collect();
        if let Some(command_name) = split.first() {

            for command in &self.commands {
                if (command.name.eq_ignore_ascii_case(command_name)) {
                    let rest = &split[1..];
                    (command.lambda)(rest, client);

                    return Ok(());
                }
            }

            return Err(format!("Could not find command '{}'", command_name));
        }

        return Ok(())
    }

    pub fn get_completions(&self, s: &str) -> Vec<String> {
        let Some((command, rest)) = s.split_once(' ') else {
            return Vec::default();
        };

        for autocomplete_handler in &self.autocomplete_handlers {
            if (command.eq_ignore_ascii_case(&autocomplete_handler.name)) {
                let splits: Vec<&str> = rest.split(' ').collect();
                let mut completes = (autocomplete_handler.lambda)(&splits);
                completes.truncate(5);
                return completes;
            }
        }

        Vec::default()
    }
}

pub struct Command<T> {
    pub name: String,
    pub lambda: Box<dyn Fn(&[&str], &mut T)>,
}

impl<T> Command<T> {
    pub fn new_drop_do(name: &str, lambda: Box<dyn Fn(&[&str], &mut T)>) -> Self {
        const prefix: &'static str = "do_";
        assert!(name.len() > prefix.len());
        assert!(name.starts_with(prefix));

        Self::new(&name[prefix.len()..], lambda)
    }
    pub fn new(name: &str, lambda: Box<dyn Fn(&[&str], &mut T)>) -> Self {
        Self {
            name: name.to_owned(),
            lambda,
        }
    }
}

pub struct AutocompleteHandler {
    pub name: String,
    pub lambda: fn(&[&str]) -> Vec<String>,
}

fn draw_text_highlight_range(s: &str, mut x: i32, y: i32, range: Range<usize>, font_size: i32, base_col: raylib_sys::Color, highlight_col: raylib_sys::Color)
{
    unsafe {
        let before = &s[0..range.start];
        let before_c = c_str_temp(before);
        let before_size = raylib_sys::MeasureText(before_c, font_size);

        let highlighted = &s[range.start..range.end];
        let highlighted_c = c_str_temp(highlighted);
        let highlighted_size = raylib_sys::MeasureText(highlighted_c, font_size);

        let after = &s[range.end..];
        let after_c = c_str_temp(after);

        raylib_sys::DrawText(before_c, x, y, font_size, base_col);
        x += before_size;
        raylib_sys::DrawText(highlighted_c, x, y, font_size, highlight_col);
        x += highlighted_size;
        raylib_sys::DrawText(after_c, x, y, font_size, base_col);
    }
}

// Road Toads: from Crunda's primitives (KeysForTextInput) and client_lib (collect_keys_for_text_input).
pub const CHAR_PRESS_MAX : usize = 8;

#[derive(Clone, Default)]
pub struct KeysForTextInput {
    pub char_pressed_count: usize,
    pub chars_pressed: [u8; CHAR_PRESS_MAX],

    pub backspace_pressed: bool,
    pub backspace_down_t: i32,
    pub shift_down: bool,
    pub control_down: bool,

    pub left_pressed: bool,
    pub right_pressed: bool,

    pub tab_pressed: bool,
    pub enter_pressed: bool,

    pub home_pressed: bool,
    pub end_pressed: bool,

    pub space_pressed: bool,

    pub z_pressed: bool,
    pub v_pressed: bool,
}

pub fn collect_keys_for_text_input() -> KeysForTextInput {
    let mut keys = KeysForTextInput::default();

    while keys.char_pressed_count < CHAR_PRESS_MAX {
        let c = unsafe {
            raylib_sys::GetCharPressed()
        };

        if (c <= 0) {
            break;
        }

        // Check if ascii char
        if (c >= 32 && c <= 125) {
            // @Hack, @TODO better way to filter these on console open.
            if (c == b'`' as i32) {
                continue;
            }

            keys.chars_pressed[keys.char_pressed_count] = c as u8;
            keys.char_pressed_count += 1;
        }
    }

    keys.shift_down = crate::key_down(raylib_sys::KeyboardKey::KEY_LEFT_SHIFT) || crate::key_down(raylib_sys::KeyboardKey::KEY_RIGHT_SHIFT);
    keys.control_down = crate::key_down(raylib_sys::KeyboardKey::KEY_LEFT_CONTROL);

    static mut static_state_backspace_down_t: i32 = 0;

    if (crate::key_down(raylib_sys::KeyboardKey::KEY_BACKSPACE)) {
        unsafe { static_state_backspace_down_t += 1 };
    }
    else {
        unsafe { static_state_backspace_down_t = 0 };
    }
    keys.backspace_down_t = unsafe { static_state_backspace_down_t };

    keys.backspace_pressed = crate::key_pressed(raylib_sys::KeyboardKey::KEY_BACKSPACE);

    keys.home_pressed = crate::key_pressed(raylib_sys::KeyboardKey::KEY_HOME);
    keys.end_pressed = crate::key_pressed(raylib_sys::KeyboardKey::KEY_END);

    keys.left_pressed = crate::key_pressed(raylib_sys::KeyboardKey::KEY_LEFT);
    keys.right_pressed = crate::key_pressed(raylib_sys::KeyboardKey::KEY_RIGHT);

    keys.tab_pressed = crate::key_pressed(raylib_sys::KeyboardKey::KEY_TAB);
    keys.enter_pressed = crate::key_pressed(raylib_sys::KeyboardKey::KEY_ENTER) || crate::key_pressed(raylib_sys::KeyboardKey::KEY_KP_ENTER);
    keys.space_pressed = crate::key_pressed(raylib_sys::KeyboardKey::KEY_SPACE);

    keys.z_pressed = crate::key_pressed(raylib_sys::KeyboardKey::KEY_Z);
    keys.v_pressed = crate::key_pressed(raylib_sys::KeyboardKey::KEY_V);

    keys
}
