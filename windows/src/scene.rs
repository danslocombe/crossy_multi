// Scenes: .rtt files in windows/tests/scenes that say where the game starts (seed, start point, controllers),
// what each controller presses (tracks), and which moments are worth looking at (marks). Functional tests,
// goto places, visual checks and recordings are all scenes. See docs/scenes.md.
//
//   seed rt10
//   ticks 160
//   controllers 3
//   start round                      # title, lobby or round
//   command set water_debug          # optional console commands, run after the start
//   at 120 lobby                     # a console command run just before this tick
//   mark go 1                        # mark <name> <tick>
//   mark drown on death p1           # mark <name> on <event> [p<N>] [<n>]: the nth (default 1st) such event
//   p1 9w8w8w8w8w8w                  # tracks, see functional_test::parse_track
//
// Captures are asked for when running, as marks with an optional offset: `drown`, `drown+8`.
//
// Playback in the live game (dev builds): goto restarts on a scene (and can fast-forward its inputs to a mark,
// then hands over control), play plays its inputs at real speed, stop ends that early.

use serde_json::Value;

use crate::{client::Client, functional_test::{self, EventWatcher, StartMode}, input::JOIN_ORDER, scripted_input};

#[derive(Debug, Clone, PartialEq)]
pub enum MarkAt {
    Tick(i64),
    // The nth (from 1) event of this type, for this controller if given.
    Event { event: String, controller: Option<usize>, nth: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub name: String,
    pub at: MarkAt,
}

pub struct Scene {
    pub path: String,
    pub seed: String,
    pub ticks: i64,
    pub controllers: usize,
    pub start: StartMode,
    pub commands: Vec<String>,
    // Console commands run just before a tick (`at`).
    pub timed_commands: Vec<(i64, String)>,
    pub marks: Vec<Mark>,
    // Per controller (from 1): its presses as (tick, buttons).
    pub tracks: Vec<(usize, Vec<(i64, u8)>)>,
}

// The events a mark can be on: the types the test JSON reports.
pub const MARK_EVENTS: [&str; 17] = ["state", "title_left", "join", "leave", "hop", "slide", "push", "block_push", "block_bridged", "death", "round_won", "game_won", "skin", "fly", "prize", "yank", "overtime"];

pub fn load(path: &str) -> Result<Scene, String> {
    match std::fs::read_to_string(path) {
        Ok(contents) => parse(path, &contents),
        Err(e) => Err(format!("Could not read scene '{}': {}", path, e)),
    }
}

pub fn parse(path: &str, contents: &str) -> Result<Scene, String> {
    let mut seed = None;
    let mut ticks = None;
    let mut controllers = None;
    let mut start = StartMode::Lobby;
    let mut commands = Vec::new();
    let mut timed_commands: Vec<(i64, String)> = Vec::new();
    let mut marks: Vec<Mark> = Vec::new();
    // (line number, controller, track text)
    let mut track_lines: Vec<(usize, usize, String)> = Vec::new();

    for (line_index, raw_line) in contents.lines().enumerate() {
        let line_number = line_index + 1;
        let line = match raw_line.split_once('#') {
            Some((before, _)) => before.trim(),
            None => raw_line.trim(),
        };
        if line.is_empty() {
            continue;
        }

        let (key, rest) = match line.split_once(char::is_whitespace) {
            Some((key, rest)) => (key, rest.trim()),
            None => (line, ""),
        };

        if key == "seed" && !rest.is_empty() {
            seed = Some(rest.to_owned());
        }
        else if key == "ticks" {
            match rest.parse::<i64>() {
                Ok(n) if n >= 1 => ticks = Some(n),
                _ => return Err(line_error(path, line_number, line, "expected a positive tick count")),
            }
        }
        else if key == "controllers" {
            match rest.parse::<usize>() {
                Ok(n) if n >= 1 && n <= JOIN_ORDER.len() => controllers = Some(n),
                _ => return Err(line_error(path, line_number, line, &format!("expected 1 to {} controllers", JOIN_ORDER.len()))),
            }
        }
        else if key == "start" {
            match StartMode::parse(rest) {
                Some(mode) => start = mode,
                None => return Err(line_error(path, line_number, line, "expected title, lobby or round")),
            }
        }
        else if key == "command" && !rest.is_empty() {
            commands.push(rest.to_owned());
        }
        else if key == "at" {
            match parse_timed_command(rest) {
                Some(timed) => timed_commands.push(timed),
                None => return Err(line_error(path, line_number, line, "expected 'at <tick> <console command>'")),
            }
        }
        else if key == "mark" {
            let mark = match parse_mark(rest) {
                Ok(mark) => mark,
                Err(e) => return Err(line_error(path, line_number, line, &e)),
            };
            for existing in marks.iter() {
                if existing.name == mark.name {
                    return Err(line_error(path, line_number, line, &format!("a second mark called '{}'", mark.name)));
                }
            }
            marks.push(mark);
        }
        else if key.len() > 1 && key.starts_with('p') {
            match key[1..].parse::<usize>() {
                Ok(n) if n >= 1 => track_lines.push((line_number, n, rest.to_owned())),
                _ => return Err(line_error(path, line_number, line, "unknown directive")),
            }
        }
        else {
            return Err(line_error(path, line_number, line, "unknown directive"));
        }
    }

    let Some(seed) = seed else {
        return Err(format!("{}: missing 'seed'", path));
    };
    let Some(ticks) = ticks else {
        return Err(format!("{}: missing 'ticks'", path));
    };
    let Some(controllers) = controllers else {
        return Err(format!("{}: missing 'controllers'", path));
    };

    let mut tracks = Vec::new();
    for (line_number, controller, text) in track_lines.iter() {
        if *controller > controllers {
            return Err(format!("{}:{}: track p{} but only {} controllers", path, line_number, controller, controllers));
        }
        for (other, _) in tracks.iter() {
            if other == controller {
                return Err(format!("{}:{}: second track for p{}", path, line_number, controller));
            }
        }

        let presses = match functional_test::parse_track(text) {
            Ok(presses) => presses,
            Err(e) => return Err(format!("{}:{}: {}", path, line_number, e)),
        };
        for (tick, _) in presses.iter() {
            if *tick > ticks {
                return Err(format!("{}:{}: p{} presses on tick {}, after the last tick {}", path, line_number, controller, tick, ticks));
            }
        }
        tracks.push((*controller, presses));
    }

    for (tick, command) in timed_commands.iter() {
        if *tick > ticks {
            return Err(format!("{}: '{}' is at tick {}, after the last tick {}", path, command, tick, ticks));
        }
    }

    for mark in marks.iter() {
        if let MarkAt::Event { controller: Some(c), .. } = &mark.at {
            if *c > controllers {
                return Err(format!("{}: mark '{}' is on p{} but only {} controllers", path, mark.name, c, controllers));
            }
        }
    }

    Ok(Scene {
        path: path.to_owned(),
        seed,
        ticks,
        controllers,
        start,
        commands,
        timed_commands,
        marks,
        tracks,
    })
}

fn line_error(path: &str, line_number: usize, line: &str, message: &str) -> String {
    format!("{}:{}: {} ('{}')", path, line_number, message, line)
}

// `<tick> <console command>`.
fn parse_timed_command(text: &str) -> Option<(i64, String)> {
    let (tick, command) = text.split_once(char::is_whitespace)?;
    match tick.parse::<i64>() {
        Ok(tick) if tick >= 1 => Some((tick, command.trim().to_owned())),
        _ => None,
    }
}

// `<name> <tick>` or `<name> on <event> [p<N>] [<n>]`.
pub fn parse_mark(text: &str) -> Result<Mark, String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return Err("expected 'mark <name> <tick>' or 'mark <name> on <event> [p<N>] [<n>]'".to_owned());
    }

    let name = words[0];
    if name.contains('+') || name.contains(',') {
        return Err(format!("mark names can't contain '+' or ',' ('{}')", name));
    }

    if words.len() == 2 {
        return match words[1].parse::<i64>() {
            Ok(tick) if tick >= 1 => Ok(Mark { name: name.to_owned(), at: MarkAt::Tick(tick) }),
            _ => Err(format!("expected a positive tick, got '{}'", words[1])),
        };
    }

    if words.len() < 3 || words[1] != "on" || words.len() > 5 {
        return Err("expected 'mark <name> <tick>' or 'mark <name> on <event> [p<N>] [<n>]'".to_owned());
    }

    let event = words[2];
    if !MARK_EVENTS.contains(&event) {
        return Err(format!("unknown event '{}', expected one of {}", event, MARK_EVENTS.join(", ")));
    }

    let mut controller = None;
    let mut nth = 1;
    for word in words[3..].iter() {
        if word.len() > 1 && word.starts_with('p') {
            match word[1..].parse::<usize>() {
                Ok(n) if n >= 1 => controller = Some(n),
                _ => return Err(format!("expected p<N>, got '{}'", word)),
            }
        }
        else {
            match word.parse::<usize>() {
                Ok(n) if n >= 1 => nth = n,
                _ => return Err(format!("expected p<N> or a count from 1, got '{}'", word)),
            }
        }
    }

    Ok(Mark { name: name.to_owned(), at: MarkAt::Event { event: event.to_owned(), controller, nth } })
}

// Puts the scene's presses into scripted input, scene tick t at tick_offset + t.
pub fn load_inputs(scene: &Scene, tick_offset: i64) {
    for (controller, presses) in scene.tracks.iter() {
        for (tick, buttons) in presses.iter() {
            scripted_input::add_buttons(controller - 1, tick_offset + tick, *buttons);
        }
    }
}

// A capture asked for: a mark, and ticks after it.
#[derive(Debug, Clone, PartialEq)]
pub struct CaptureSpec {
    pub text: String,
    pub mark: String,
    pub offset: i64,
}

// `drown`, `drown+8`.
pub fn parse_capture(text: &str) -> Result<CaptureSpec, String> {
    let text = text.trim();
    let (mark, offset) = match text.split_once('+') {
        Some((mark, offset)) => match offset.parse::<i64>() {
            Ok(n) if n >= 0 => (mark, n),
            _ => return Err(format!("expected <mark>+<ticks>, got '{}'", text)),
        },
        None => (text, 0),
    };
    if mark.is_empty() {
        return Err(format!("expected a mark name, got '{}'", text));
    }
    Ok(CaptureSpec { text: text.to_owned(), mark: mark.to_owned(), offset })
}

// A comma separated list. `all` is every mark at +0.
pub fn parse_capture_list(text: &str, marks: &[Mark]) -> Result<Vec<CaptureSpec>, String> {
    let mut specs = Vec::new();
    if text.trim() == "all" {
        for mark in marks.iter() {
            specs.push(CaptureSpec { text: mark.name.clone(), mark: mark.name.clone(), offset: 0 });
        }
        return Ok(specs);
    }

    for part in text.split(',') {
        if part.trim().is_empty() {
            continue;
        }
        let spec = parse_capture(part)?;
        if mark_index(marks, &spec.mark).is_none() {
            return Err(format!("no mark '{}' in the scene (marks: {})", spec.mark, mark_names(marks)));
        }
        specs.push(spec);
    }
    Ok(specs)
}

pub fn mark_index(marks: &[Mark], name: &str) -> Option<usize> {
    for (i, mark) in marks.iter().enumerate() {
        if mark.name == name {
            return Some(i);
        }
    }
    None
}

pub fn mark_names(marks: &[Mark]) -> String {
    let mut names = Vec::new();
    for mark in marks.iter() {
        names.push(mark.name.clone());
    }
    if names.is_empty() {
        return "none".to_owned();
    }
    names.join(", ")
}

// Which tick each mark lands on: tick marks straight away, event marks as their events come in.
pub struct MarkTracker {
    pub ticks: Vec<Option<i64>>,
    // Events matched so far per mark, for `<n>`.
    seen: Vec<usize>,
}

impl MarkTracker {
    pub fn new(marks: &[Mark]) -> Self {
        let mut ticks = Vec::with_capacity(marks.len());
        for mark in marks.iter() {
            match &mark.at {
                MarkAt::Tick(t) => ticks.push(Some(*t)),
                MarkAt::Event { .. } => ticks.push(None),
            }
        }
        Self { ticks, seen: vec![0; marks.len()] }
    }

    // Takes one tick's events. Returns the marks that landed on them.
    pub fn on_events(&mut self, marks: &[Mark], events: &[Value]) -> Vec<usize> {
        let mut landed = Vec::new();
        for event in events.iter() {
            let event_type = event["type"].as_str().unwrap_or("");
            let event_controller = event["controller"].as_u64();
            let tick = event["tick"].as_i64().unwrap_or(0);
            for (i, mark) in marks.iter().enumerate() {
                if self.ticks[i].is_some() {
                    continue;
                }
                let MarkAt::Event { event, controller, nth } = &mark.at else {
                    continue;
                };
                if event != event_type {
                    continue;
                }
                if let Some(c) = controller {
                    if event_controller != Some(*c as u64) {
                        continue;
                    }
                }
                self.seen[i] += 1;
                if self.seen[i] == *nth {
                    self.ticks[i] = Some(tick);
                    landed.push(i);
                }
            }
        }
        landed
    }
}

// windows/tests/scenes, next to windows/resources. Not shipped.
pub fn scenes_dir() -> String {
    format!("{}/../tests/scenes", crate::resource_dir())
}

// The scene names (file stems), sorted.
pub fn scene_names() -> Vec<String> {
    let mut names = Vec::new();
    let Ok(entries) = std::fs::read_dir(scenes_dir()) else {
        return names;
    };
    for entry in entries {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        if path.extension().and_then(std::ffi::OsStr::to_str) != Some("rtt") {
            continue;
        }
        if let Some(stem) = path.file_stem().and_then(std::ffi::OsStr::to_str) {
            names.push(stem.to_owned());
        }
    }
    names.sort();
    names
}

// A scene by name (windows/tests/scenes/<name>.rtt), or by path.
pub fn find(name: &str) -> Result<Scene, String> {
    if name.ends_with(".rtt") && std::path::Path::new(name).exists() {
        return load(name);
    }
    let path = format!("{}/{}.rtt", scenes_dir(), name);
    if !std::path::Path::new(&path).exists() {
        return Err(format!("No scene '{}' (in {}); 'goto' lists them", name, scenes_dir()));
    }
    load(&path)
}

// Restarts the game where the scene starts: its seed, start point and commands.
pub fn restart(client: &mut Client, scene: &Scene) {
    client.pause = None;
    client.goto_loby_seed(&scene.seed, Some(false));
    client.title_screen = match scene.start {
        StartMode::Title => Some(Default::default()),
        _ => None,
    };
    functional_test::setup(client, scene.start, scene.controllers);
    for command in scene.commands.iter() {
        crate::console::run_command(command, client);
    }
}

// The scene's `at` commands for this tick, just before its Client::tick.
pub fn run_timed_commands(timed_commands: &[(i64, String)], scene_tick: i64, client: &mut Client) {
    for (tick, command) in timed_commands.iter() {
        if *tick == scene_tick {
            crate::console::run_command(command, client);
        }
    }
}

// A scene playing in the live game.
struct Playback {
    name: String,
    // Scene tick t is tick base + t.
    base: i64,
    ticks: i64,
    timed_commands: Vec<(i64, String)>,
    marks: Vec<Mark>,
    tracker: MarkTracker,
    watcher: EventWatcher,
    real_input_before: bool,
}

static mut g_playback: Option<Playback> = None;

pub fn playing() -> bool {
    unsafe { (*std::ptr::addr_of!(g_playback)).is_some() }
}

// goto <scene> [<mark>[+N]]: restarts on the scene; with a mark, replays its inputs as fast as possible to that
// moment. Either way control is the player's straight after.
pub fn goto(client: &mut Client, name: &str, at: Option<&str>) -> Result<(), String> {
    if client.session.game.is_online() {
        return Err("scenes restart the game: local games only".to_owned());
    }
    let scene = find(name)?;
    if scene.start == StartMode::Net {
        return Err(format!("{} starts a networked game: it only plays as a test (scenes.py run, rt.py)", name));
    }
    let mut target = None;
    if let Some(at) = at {
        let spec = parse_capture(at)?;
        let Some(index) = mark_index(&scene.marks, &spec.mark) else {
            return Err(format!("No mark '{}' in {} (marks: {})", spec.mark, name, mark_names(&scene.marks)));
        };
        target = Some((index, spec));
    }

    stop(client);
    restart(client, &scene);

    let Some((index, spec)) = target else {
        info!("goto {}: seed '{}', {} start", name, scene.seed, scene.start.name());
        return Ok(());
    };

    let base = scripted_input::tick();
    scripted_input::clear();
    load_inputs(&scene, base);
    let real_input_before = crate::launch_args::real_input();
    crate::launch_args::set_real_input(false);
    let volume = unsafe { raylib_sys::GetMasterVolume() };
    unsafe { raylib_sys::SetMasterVolume(0.0) };

    let mut tracker = MarkTracker::new(&scene.marks);
    let mut watcher = EventWatcher::new(scene.controllers);
    let mut reached = None;
    // Past the scene's end is allowed, for offsets after a late mark.
    let limit = scene.ticks + spec.offset;
    let mut t = 0;
    while t < limit {
        t += 1;
        scripted_input::set_tick(base + t);
        run_timed_commands(&scene.timed_commands, t, client);
        client.tick();
        let events = watcher.step(t, client);
        tracker.on_events(&scene.marks, &events);
        if let Some(mark_tick) = tracker.ticks[index] {
            if t >= mark_tick + spec.offset {
                reached = Some(t);
                break;
            }
        }
    }

    scripted_input::clear();
    scripted_input::set_tick(base);
    crate::launch_args::set_real_input(real_input_before);
    unsafe { raylib_sys::SetMasterVolume(volume) };

    match reached {
        Some(t) => {
            info!("goto {} {}: tick {}, you have control", name, spec.text, t);
            Ok(())
        },
        None => Err(format!("goto {}: mark '{}' didn't happen in {} ticks; stopped there", name, spec.mark, t)),
    }
}

// play <scene>: restarts on it and plays its inputs at real speed; control returns at the end (or on stop).
pub fn play(client: &mut Client, name: &str) -> Result<(), String> {
    if client.session.game.is_online() {
        return Err("scenes restart the game: local games only".to_owned());
    }
    let scene = find(name)?;
    if scene.start == StartMode::Net {
        return Err(format!("{} starts a networked game: it only plays as a test (scenes.py run, rt.py)", name));
    }
    stop(client);
    restart(client, &scene);

    let base = scripted_input::tick();
    scripted_input::clear();
    load_inputs(&scene, base);
    let real_input_before = crate::launch_args::real_input();
    crate::launch_args::set_real_input(false);

    info!("play {}: {} ticks, marks: {}", name, scene.ticks, mark_names(&scene.marks));
    let playback = Playback {
        name: name.to_owned(),
        base,
        ticks: scene.ticks,
        tracker: MarkTracker::new(&scene.marks),
        watcher: EventWatcher::new(scene.controllers),
        timed_commands: scene.timed_commands,
        marks: scene.marks,
        real_input_before,
    };
    unsafe {
        g_playback = Some(playback);
    }
    Ok(())
}

// Ends a play early; control returns to the player.
pub fn stop(_client: &mut Client) {
    let playback = unsafe { (*std::ptr::addr_of_mut!(g_playback)).take() };
    if let Some(playback) = playback {
        scripted_input::clear();
        crate::launch_args::set_real_input(playback.real_input_before);
        info!("play {}: stopped, you have control", playback.name);
    }
}

// Before every Client::tick while playing (but not while it's paused).
pub fn before_tick(tick: i64, client: &mut Client) {
    let (timed_commands, scene_tick) = unsafe {
        match (*std::ptr::addr_of!(g_playback)).as_ref() {
            // Copied, as a command can end the playback.
            Some(playback) => (playback.timed_commands.clone(), tick - playback.base),
            None => return,
        }
    };
    run_timed_commands(&timed_commands, scene_tick, client);
}

// After every Client::tick while playing: report marks as they pass, and finish at the end.
pub fn after_tick(tick: i64, client: &mut Client) {
    let playback = unsafe {
        match (*std::ptr::addr_of_mut!(g_playback)).as_mut() {
            Some(playback) => playback,
            None => return,
        }
    };

    let t = tick - playback.base;
    let events = playback.watcher.step(t, client);
    for i in playback.tracker.on_events(&playback.marks, &events) {
        info!("play {}: mark '{}' at tick {}", playback.name, playback.marks[i].name, t);
    }
    for mark in playback.marks.iter() {
        if mark.at == MarkAt::Tick(t) {
            info!("play {}: mark '{}' at tick {}", playback.name, mark.name, t);
        }
    }

    if t >= playback.ticks {
        info!("play {}: finished", playback.name);
        stop(client);
    }
}

#[cfg(test)]
mod tests;
