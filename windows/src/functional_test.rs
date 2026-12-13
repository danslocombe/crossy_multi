// Functional tests (--test) and input recording (--record). See docs/functional-tests-spec.md and
// docs/scenes.md.
//
// A test plays a scene (scene.rs: a .rtt file of metadata, marks and one input track per controller) in test
// mode and writes what happened as JSON: events (state changes, joins, hops, pushes, deaths, wins...), the
// state after every tick, when each mark landed, and the captures asked for with --capture. Tests are Python
// scripts (windows/tests/functional) that assert on the JSON. EventWatcher (the events) is shared with scene
// playback in the live game, so marks land on the same ticks everywhere.

use std::collections::BTreeMap;

use crossy_multi_core::{crossy_ruleset::{AliveState, CrossyRulesetFST}, map::RowType, player::MoveState, PlayerId, Pos};
use serde_json::{json, Value};

use crate::{client::Client, input::JOIN_ORDER, scene::{self, CaptureSpec, Mark, MarkTracker, Scene}, scripted_input};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartMode {
    Title,
    Lobby,
    Round,
    // A networked game against bots in this process (--net-loopback): one player per peer, straight into a round.
    // Only in --test; the controllers' tracks drive this window's player.
    Net,
}

impl StartMode {
    pub fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("title") {
            return Some(Self::Title);
        }
        if s.eq_ignore_ascii_case("lobby") {
            return Some(Self::Lobby);
        }
        if s.eq_ignore_ascii_case("round") {
            return Some(Self::Round);
        }
        if s.eq_ignore_ascii_case("net") {
            return Some(Self::Net);
        }
        None
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Lobby => "lobby",
            Self::Round => "round",
            Self::Net => "net",
        }
    }
}

// Loads a scene for a test run and puts its tracks into scripted_input.
pub fn load(path: &str) -> Result<Scene, String> {
    let scene = scene::load(path)?;
    scene::load_inputs(&scene, 0);
    Ok(scene)
}

// A track is `<buttons><wait>` tokens from tick 1: the buttons (w a s d x) are pressed on the current tick,
// then the track waits <wait> ticks (default 0). A token with no buttons is a pure wait.
// Returns (tick, buttons) for every press.
pub fn parse_track(text: &str) -> Result<Vec<(i64, u8)>, String> {
    let bytes = text.as_bytes();
    let mut presses = Vec::new();
    let mut tick: i64 = 1;
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }

        let token_start = i;
        let mut buttons = 0;
        while i < bytes.len() {
            let button = match bytes[i] {
                b'w' => scripted_input::BUTTON_UP,
                b'a' => scripted_input::BUTTON_LEFT,
                b's' => scripted_input::BUTTON_DOWN,
                b'd' => scripted_input::BUTTON_RIGHT,
                b'x' => scripted_input::BUTTON_ACTION,
                _ => break,
            };
            buttons |= button;
            i += 1;
        }

        let digits_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }

        if i == token_start {
            return Err(format!("unexpected '{}' at column {} of the track", bytes[i] as char, i + 1));
        }

        let mut wait: i64 = 0;
        if i > digits_start {
            match text[digits_start..i].parse::<i64>() {
                Ok(n) => wait = n,
                Err(_) => return Err(format!("bad wait '{}'", &text[digits_start..i])),
            }
        }

        if buttons != 0 {
            presses.push((tick, buttons));
            tick += 1 + wait;
        }
        else {
            tick += wait;
        }
    }

    Ok(presses)
}

// The inverse of parse_track, for recordings. buttons is indexed by tick (index 0 unused).
pub fn encode_track(buttons: &[u8]) -> String {
    let mut presses = Vec::new();
    for (tick, b) in buttons.iter().enumerate() {
        if tick >= 1 && *b != 0 {
            presses.push((tick as i64, *b));
        }
    }

    let mut out = String::new();
    if let Some((first, _)) = presses.first() {
        if *first > 1 {
            out.push_str(&format!("{}", first - 1));
        }
    }

    for (i, (tick, b)) in presses.iter().enumerate() {
        if !out.is_empty() {
            out.push(' ');
        }

        if b & scripted_input::BUTTON_UP != 0 { out.push('w'); }
        if b & scripted_input::BUTTON_LEFT != 0 { out.push('a'); }
        if b & scripted_input::BUTTON_DOWN != 0 { out.push('s'); }
        if b & scripted_input::BUTTON_RIGHT != 0 { out.push('d'); }
        if b & scripted_input::BUTTON_ACTION != 0 { out.push('x'); }

        // Always written between presses so two presses never run together into one token.
        if let Some((next, _)) = presses.get(i + 1) {
            out.push_str(&format!("{}", next - tick - 1));
        }
    }

    out
}

// Puts the client where tick 1 of a test or recording begins.
pub fn setup(client: &mut Client, start: StartMode, controllers: usize) {
    match start {
        StartMode::Title => {},
        StartMode::Lobby => {
            crate::console::run_command("skip_title", client);
        },
        StartMode::Round => {
            crate::console::run_command(&format!("start_round {}", controllers), client);
        },
        // main.rs starts the networked game (Client::start_net) straight after.
        StartMode::Net => {},
    }
}

// A networked game's session at the end of a run (the JSON's "net").
#[derive(Clone, Copy, Default)]
struct NetSummary {
    frame: u32,
    confirmed: u32,
    complete: u32,
    rollbacks: u32,
    rolled_back_frames: u32,
    max_rollback: u32,
    stalled: u32,
    waited: u32,
    desyncs: u32,
    removed: bool,
    // Every other peer heard from.
    connected: bool,
    // To the first other peer, in ms.
    rtt_ms: Option<f32>,
    sent_messages: u64,
    received_messages: u64,
}

fn net_summary(net: &crate::net_game::NetGame) -> NetSummary {
    let session = &net.session;
    let stats = &session.stats;
    let mut connected = true;
    let mut rtt_ms = None;
    for p in 0..net.args.peers.len() {
        if p == net.local_peer {
            continue;
        }
        let peer = crossy_rollback::PeerId(p as u8);
        if !session.heard_from(peer) {
            connected = false;
        }
        if rtt_ms.is_none() {
            if let Some(rtt) = session.rtt(peer) {
                rtt_ms = Some(rtt * 1000.0 / 60.0);
            }
        }
    }
    NetSummary {
        frame: session.frame(),
        confirmed: session.confirmed_frame(),
        complete: session.complete_frame(),
        rollbacks: stats.rollbacks,
        rolled_back_frames: stats.rolled_back_frames,
        max_rollback: stats.max_rollback,
        stalled: stats.stalled,
        waited: stats.waited,
        desyncs: stats.desyncs,
        removed: session.is_removed(),
        connected,
        rtt_ms,
        sent_messages: net.sent_messages,
        received_messages: net.received_messages,
    }
}

fn net_summary_json(net: &NetSummary) -> Value {
    json!({
        "frame": net.frame,
        "confirmed": net.confirmed,
        "complete": net.complete,
        "rollbacks": net.rollbacks,
        "rolled_back_frames": net.rolled_back_frames,
        "max_rollback": net.max_rollback,
        "stalled": net.stalled,
        "waited": net.waited,
        "desyncs": net.desyncs,
        "removed": net.removed,
        "connected": net.connected,
        "rtt_ms": net.rtt_ms,
        "sent_messages": net.sent_messages,
        "received_messages": net.received_messages,
    })
}

#[derive(Clone, PartialEq)]
struct PlayerSnapshot {
    controller: usize,
    player_id: u8,
    // Grid position, None while on a log.
    pos: Option<(i32, i32)>,
    on_log: bool,
    moving_to: Option<(i32, i32)>,
    moving: bool,
    pushed_by: Option<usize>,
    alive: &'static str,
    wins: u8,
    skin: String,
}

#[derive(Clone)]
struct Snapshot {
    state: &'static str,
    round: u8,
    screen_y: i32,
    title: bool,
    // One per controller, None if it has no player.
    players: Vec<Option<PlayerSnapshot>>,
    winner: Option<usize>,
    corpses: usize,
    crowns: usize,
}

// Which framebuffer a capture saves: the 160x160 game (pixel) or the window's image after the screen shader
// (screen, rendered offscreen at a fixed size).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureClass {
    Pixel,
    Screen,
}

impl CaptureClass {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pixel => "pixel",
            Self::Screen => "screen",
        }
    }
}

// A --capture: the mark it's on (index into the scene's marks), and its tick once the mark has landed.
struct CaptureRequest {
    spec: CaptureSpec,
    mark: usize,
    tick: Option<i64>,
    done: bool,
}

// The events between one tick and the next, from snapshots of the client. Call step after every Client::tick.
pub struct EventWatcher {
    controllers: usize,
    prev: Option<Snapshot>,
}

impl EventWatcher {
    pub fn new(controllers: usize) -> Self {
        Self { controllers, prev: None }
    }

    // This tick's events (JSON, as in the test output).
    pub fn step(&mut self, tick: i64, client: &Client) -> Vec<Value> {
        let (events, _) = self.step_snapshot(tick, client);
        events
    }

    fn step_snapshot(&mut self, tick: i64, client: &Client) -> (Vec<Value>, Snapshot) {
        let now = take_snapshot(client, self.controllers);
        let events = record_events(self.prev.as_ref(), tick, client, &now);
        self.prev = Some(now.clone());
        (events, now)
    }
}

pub struct TestRun {
    input: String,
    seed: String,
    ticks: i64,
    controllers: usize,
    start: StartMode,
    marks: Vec<Mark>,
    tracker: MarkTracker,
    capture_requests: Vec<CaptureRequest>,
    capture_class: CaptureClass,
    // In framebuffer pixels: x, y, w, h.
    capture_region: Option<(i32, i32, i32, i32)>,
    json_path: String,
    ticks_per_frame: i64,
    state_every: i64,

    last_tick: i64,
    watcher: EventWatcher,
    events: Vec<Value>,
    states: Vec<Value>,
    captures: Vec<Value>,
    // Row types seen on screen, per round.
    map: BTreeMap<u8, BTreeMap<i32, String>>,
    // A networked game's session, as of the last tick.
    net: Option<NetSummary>,
}

static mut g_run: Option<TestRun> = None;

pub fn begin(scene: &Scene, captures: Vec<CaptureSpec>, capture_class: CaptureClass, capture_region: Option<(i32, i32, i32, i32)>, json_path: &str, ticks_per_frame: i64, state_every: i64) {
    // Captures are saved next to the JSON before it's written.
    if let Some(parent) = std::path::Path::new(json_path).parent() {
        if !parent.as_os_str().is_empty() {
            _ = std::fs::create_dir_all(parent);
        }
    }

    let tracker = MarkTracker::new(&scene.marks);
    let mut capture_requests = Vec::new();
    for spec in captures {
        let Some(mark) = scene::mark_index(&scene.marks, &spec.mark) else {
            continue;
        };
        let mut tick = None;
        if let Some(t) = tracker.ticks[mark] {
            tick = Some(t + spec.offset);
        }
        capture_requests.push(CaptureRequest { spec, mark, tick, done: false });
    }

    let run = TestRun {
        input: scene.path.clone(),
        seed: scene.seed.clone(),
        ticks: scene.ticks,
        controllers: scene.controllers,
        start: scene.start,
        marks: scene.marks.clone(),
        tracker,
        capture_requests,
        capture_class,
        capture_region,
        json_path: json_path.to_owned(),
        ticks_per_frame,
        state_every,
        last_tick: 0,
        watcher: EventWatcher::new(scene.controllers),
        events: Vec::new(),
        states: Vec::new(),
        captures: Vec::new(),
        map: BTreeMap::new(),
        net: None,
    };

    unsafe {
        g_run = Some(run);
    }

    // On a panic, write what we have so the test can see what led up to it.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = match info.payload().downcast_ref::<&str>() {
            Some(s) => s.to_string(),
            None => match info.payload().downcast_ref::<String>() {
                Some(s) => s.clone(),
                None => "unknown panic".to_owned(),
            },
        };
        let location = match info.location() {
            Some(l) => format!(" at {}:{}", l.file(), l.line()),
            None => String::new(),
        };
        write(false, Some(format!("{}{}", message, location)));
        default_hook(info);
    }));
}

pub fn running() -> bool {
    unsafe { (*std::ptr::addr_of!(g_run)).is_some() }
}

fn run_mut() -> &'static mut TestRun {
    unsafe { (*std::ptr::addr_of_mut!(g_run)).as_mut().unwrap() }
}

pub fn finished(tick: i64) -> bool {
    tick >= run_mut().ticks
}

// The --capture specs due at this tick (after after_tick), as their text.
pub fn captures_due(tick: i64) -> Vec<String> {
    let mut due = Vec::new();
    for request in run_mut().capture_requests.iter() {
        if !request.done && request.tick == Some(tick) {
            due.push(request.spec.text.clone());
        }
    }
    due
}

pub fn capture_class() -> CaptureClass {
    run_mut().capture_class
}

pub fn capture_region() -> Option<(i32, i32, i32, i32)> {
    run_mut().capture_region
}

// Where a capture goes: next to the JSON, as <mark>.<class>.png or <mark>_<offset>.<class>.png (no '+' in file
// names, some tools choke on it).
pub fn capture_path(spec: &str) -> String {
    let run = run_mut();
    let dir = match std::path::Path::new(&run.json_path).parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.to_string_lossy().into_owned(),
        _ => ".".to_owned(),
    };
    format!("{}/{}.{}.png", dir, spec.replace('+', "_"), run.capture_class.name())
}

pub fn add_capture(spec: &str, tick: i64, path: &str) {
    let run = run_mut();
    for request in run.capture_requests.iter_mut() {
        if request.spec.text == spec {
            request.done = true;
        }
    }
    let class = run.capture_class.name();
    run.captures.push(json!({ "capture": spec, "tick": tick, "class": class, "path": path }));
}

// Called after every Client::tick.
pub fn after_tick(tick: i64, client: &Client) {
    let run = run_mut();
    let (events, snapshot) = run.watcher.step_snapshot(tick, client);

    if let Some(net) = client.net.as_ref() {
        run.net = Some(net_summary(net));
    }

    record_map_rows(run, client, &snapshot);

    run.tracker.on_events(&run.marks, &events);
    for request in run.capture_requests.iter_mut() {
        if request.tick.is_none() {
            if let Some(t) = run.tracker.ticks[request.mark] {
                request.tick = Some(t + request.spec.offset);
            }
        }
    }
    run.events.extend(events);

    if (tick - 1) % run.state_every == 0 {
        run.states.push(snapshot_json(tick, &snapshot));
    }

    run.last_tick = tick;
}

fn state_name(fst: &CrossyRulesetFST) -> &'static str {
    match fst {
        CrossyRulesetFST::Lobby { .. } => "Lobby",
        CrossyRulesetFST::RoundWarmup(_) => "RoundWarmup",
        CrossyRulesetFST::Round(_) => "Round",
        CrossyRulesetFST::RoundCooldown(_) => "RoundCooldown",
        CrossyRulesetFST::EndWinner(_) => "EndWinner",
        CrossyRulesetFST::EndAllLeft(_) => "EndAllLeft",
    }
}

fn alive_name(alive: AliveState) -> &'static str {
    match alive {
        AliveState::NotInGame => "NotInGame",
        AliveState::Alive => "Alive",
        AliveState::Dead => "Dead",
    }
}

fn controller_for_player(client: &Client, controllers: usize, id: PlayerId) -> Option<usize> {
    for c in 0..controllers {
        if client.player_input_controller.player_for_device(JOIN_ORDER[c]) == Some(id) {
            return Some(c + 1);
        }
    }
    None
}

fn take_snapshot(client: &Client, controllers: usize) -> Snapshot {
    let top = client.timeline.top_state();
    let fst = &top.rules_state.fst;
    let win_counts = fst.winner_counts();

    let mut players = Vec::new();
    for c in 0..controllers {
        let mut player = None;
        if let Some(id) = client.player_input_controller.player_for_device(JOIN_ORDER[c]) {
            if let Some(state) = top.player_states.get(id) {
                let mut pos = None;
                let mut on_log = false;
                match &state.pos {
                    Pos::Coord(p) => pos = Some((p.x, p.y)),
                    Pos::Lillipad(_) => on_log = true,
                    Pos::Absolute(_) => {},
                }

                let mut moving = false;
                let mut moving_to = None;
                let mut pushed_by = None;
                if let MoveState::Moving(moving_state) = &state.move_state {
                    moving = true;
                    if let Pos::Coord(target) = &moving_state.target {
                        moving_to = Some((target.x, target.y));
                    }
                    if let Some(pusher) = moving_state.push_info.pushed_by {
                        pushed_by = controller_for_player(client, controllers, pusher);
                    }
                }

                let mut skin = String::new();
                for local in client.entities.players.inner.iter() {
                    if local.player_id == id {
                        skin = format!("{:?}", local.skin.player_skin);
                    }
                }

                let wins = match win_counts.get(id) {
                    Some(w) => *w,
                    None => 0,
                };

                player = Some(PlayerSnapshot {
                    controller: c + 1,
                    player_id: id.0,
                    pos,
                    on_log,
                    moving_to,
                    moving,
                    pushed_by,
                    alive: alive_name(fst.get_player_alive(id)),
                    wins,
                    skin,
                });
            }
        }
        players.push(player);
    }

    let mut winner = None;
    if let CrossyRulesetFST::EndWinner(state) = fst {
        winner = controller_for_player(client, controllers, state.winner_id);
    }

    Snapshot {
        state: state_name(fst),
        round: fst.get_round_id(),
        screen_y: fst.get_screen_y(),
        title: client.title_screen.is_some(),
        players,
        winner,
        corpses: client.entities.corpses.inner.len(),
        crowns: client.entities.crowns.inner.len(),
    }
}

fn row_type_name(row_type: &RowType) -> String {
    let debug = format!("{:?}", row_type);
    let mut name = String::new();
    for c in debug.chars() {
        if !c.is_ascii_alphanumeric() {
            break;
        }
        name.push(c);
    }
    name
}

// Rows on screen this tick. The client draws these, so they're already generated.
fn record_map_rows(run: &mut TestRun, client: &Client, snapshot: &Snapshot) {
    let rows = run.map.entry(snapshot.round).or_default();
    for y in snapshot.screen_y..(snapshot.screen_y + 20) {
        if rows.contains_key(&y) {
            continue;
        }
        let row = client.timeline.map().get_row(snapshot.round, y);
        rows.insert(y, row_type_name(&row.row_type));
    }
}

// Why a player died, mirroring core's should_kill.
fn death_cause(client: &Client, snapshot: &Snapshot, player: &PlayerSnapshot) -> &'static str {
    if player.on_log {
        return "log";
    }

    let Some((_, y)) = player.pos else {
        return "other";
    };

    // core: SCREEN_SIZE (20 rows) + SCREEN_KILL_BUFFER (4).
    if y > snapshot.screen_y + 20 + 4 {
        return "screen";
    }

    match client.timeline.map().get_row(snapshot.round, y).row_type {
        RowType::River(_) | RowType::LobbyRiver => "river",
        RowType::Road(_) => "road",
        _ => "other",
    }
}

fn pos_json(pos: Option<(i32, i32)>) -> Value {
    match pos {
        Some((x, y)) => json!([x, y]),
        None => Value::Null,
    }
}

// The events between prev and now.
fn record_events(prev: Option<&Snapshot>, tick: i64, client: &Client, now: &Snapshot) -> Vec<Value> {
    let mut events = Vec::new();

    let state_changed = match prev {
        Some(p) => p.state != now.state || p.round != now.round,
        None => true,
    };
    if state_changed {
        events.push(json!({ "tick": tick, "type": "state", "state": now.state, "round": now.round }));
    }

    if let Some(p) = prev {
        if p.title && !now.title {
            events.push(json!({ "tick": tick, "type": "title_left" }));
        }
    }

    for c in 0..now.players.len() {
        let before = match prev {
            Some(p) => p.players[c].as_ref(),
            None => None,
        };
        let after = now.players[c].as_ref();
        let controller = c + 1;

        match (before, after) {
            (None, Some(a)) => {
                events.push(json!({ "tick": tick, "type": "join", "controller": controller, "player_id": a.player_id }));
            },
            (Some(b), None) => {
                events.push(json!({ "tick": tick, "type": "leave", "controller": controller, "player_id": b.player_id }));
            },
            _ => {},
        }

        let Some(a) = after else {
            continue;
        };

        let was_moving = match before {
            Some(b) => b.moving,
            None => false,
        };
        if a.moving && !was_moving {
            let from = match before {
                Some(b) => b.pos,
                None => a.pos,
            };
            events.push(json!({ "tick": tick, "type": "hop", "controller": controller, "from": pos_json(from), "to": pos_json(a.moving_to) }));
        }

        let was_pushed = match before {
            Some(b) => b.pushed_by.is_some(),
            None => false,
        };
        if let Some(by) = a.pushed_by {
            if !was_pushed {
                events.push(json!({ "tick": tick, "type": "push", "controller": controller, "by": by }));
            }
        }

        let was_dead = match before {
            Some(b) => b.alive == "Dead",
            None => false,
        };
        if a.alive == "Dead" && !was_dead {
            let cause = death_cause(client, now, a);
            // Mid-hop, core checks cars at the hop's target; the position only changes on landing.
            events.push(json!({ "tick": tick, "type": "death", "controller": controller, "cause": cause, "pos": pos_json(a.pos), "moving_to": pos_json(a.moving_to) }));
        }

        let wins_before = match before {
            Some(b) => b.wins,
            None => 0,
        };
        if a.wins > wins_before {
            events.push(json!({ "tick": tick, "type": "round_won", "controller": controller, "wins": a.wins }));
        }

        if let Some(b) = before {
            if b.skin != a.skin && !b.skin.is_empty() {
                events.push(json!({ "tick": tick, "type": "skin", "controller": controller, "skin": a.skin }));
            }
        }
    }

    if let Some(w) = now.winner {
        let had_winner = match prev {
            Some(p) => p.winner.is_some(),
            None => false,
        };
        if !had_winner {
            events.push(json!({ "tick": tick, "type": "game_won", "controller": w }));
        }
    }

    events
}

fn snapshot_json(tick: i64, s: &Snapshot) -> Value {
    let mut players = Vec::new();
    for p in s.players.iter() {
        if let Some(p) = p {
            players.push(json!({
                "controller": p.controller,
                "player_id": p.player_id,
                "pos": pos_json(p.pos),
                "on_log": p.on_log,
                "moving": p.moving,
                "pushed_by": p.pushed_by,
                "alive": p.alive,
                "wins": p.wins,
                "skin": p.skin,
            }));
        }
    }

    json!({
        "tick": tick,
        "state": s.state,
        "round": s.round,
        "screen_y": s.screen_y,
        "title": s.title,
        "players": players,
        "corpses": s.corpses,
        "crowns": s.crowns,
    })
}

// Writes the JSON. Called when the run completes, and from the panic hook.
pub fn write(completed: bool, panic: Option<String>) {
    let run = unsafe {
        match (*std::ptr::addr_of!(g_run)).as_ref() {
            Some(run) => run,
            None => return,
        }
    };

    let mut controllers = Vec::new();
    for c in 0..run.controllers {
        controllers.push(json!({ "controller": c + 1, "device": format!("{:?}", JOIN_ORDER[c]).to_lowercase() }));
    }

    let mut map = serde_json::Map::new();
    for (round, rows) in run.map.iter() {
        let mut row_list = Vec::new();
        for (y, row_type) in rows.iter() {
            row_list.push(json!({ "y": y, "type": row_type }));
        }
        map.insert(format!("{}", round), Value::Array(row_list));
    }

    let mut marks = serde_json::Map::new();
    for (i, mark) in run.marks.iter().enumerate() {
        marks.insert(mark.name.clone(), json!(run.tracker.ticks[i]));
    }

    let mut missing_captures = Vec::new();
    for request in run.capture_requests.iter() {
        if !request.done {
            missing_captures.push(json!(request.spec.text));
        }
    }

    let mut net = Value::Null;
    if let Some(summary) = run.net.as_ref() {
        net = net_summary_json(summary);
    }

    let output = json!({
        "version": 2,
        "input": run.input,
        "seed": run.seed,
        "start": run.start.name(),
        "ticks": run.ticks,
        "last_tick": run.last_tick,
        "ticks_per_frame": run.ticks_per_frame,
        "state_every": run.state_every,
        "completed": completed,
        "panic": panic,
        "controllers": controllers,
        "events": run.events,
        "states": run.states,
        "marks": marks,
        "captures": run.captures,
        "missing_captures": missing_captures,
        "map": map,
        "net": net,
    });

    let text = match serde_json::to_string_pretty(&output) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("Could not serialise test results: {}", e);
            return;
        }
    };

    if let Some(parent) = std::path::Path::new(&run.json_path).parent() {
        if !parent.as_os_str().is_empty() {
            _ = std::fs::create_dir_all(parent);
        }
    }

    if let Err(e) = std::fs::write(&run.json_path, text) {
        eprintln!("Could not write {}: {}", run.json_path, e);
    }
}

// Writes the presses recorded from real devices as a test file.
pub fn write_recording(path: &str, seed: &str, start: StartMode, controllers: usize, last_tick: i64) {
    let mut tracks = Vec::new();
    let mut used = controllers;
    for device in 0..scripted_input::DEVICE_COUNT {
        let buttons = scripted_input::recorded(device);
        let track = encode_track(&buttons);
        if !track.is_empty() {
            used = used.max(device + 1);
        }
        tracks.push(track);
    }

    let mut out = String::new();
    out.push_str("# Recorded with --record.\n");
    out.push_str(&format!("seed {}\n", seed));
    out.push_str(&format!("ticks {}\n", last_tick.max(1)));
    out.push_str(&format!("controllers {}\n", used.max(1)));
    out.push_str(&format!("start {}\n", start.name()));
    for c in 0..used.max(1) {
        if tracks[c].is_empty() {
            out.push_str(&format!("p{}\n", c + 1));
        }
        else {
            out.push_str(&format!("p{} {}\n", c + 1, tracks[c]));
        }
    }

    match std::fs::write(path, out) {
        Ok(()) => {
            info!("Wrote recording {}", path);
        },
        Err(e) => {
            err!("Could not write recording {}: {}", path, e);
        },
    }
}

#[cfg(test)]
mod tests;
