// Command line arguments. Everything except --debug is dev only (ignored in publish builds).
// Frames and ticks are the same unless --ticks-per-frame is above 1.
//
//   --debug                    Debug mode (console log lines on screen).
//   --seed <seed>              Fixed map seed instead of a random one.
//   --screenshot <ticks>       Run for <ticks> ticks then exit, capturing the last one
//                              (or every --screenshot-interval ticks). Windowed, muted.
//   --screenshot-interval <n>  Capture every n ticks.
//   --screenshot-dir <dir>     Where captures go (created if missing), default '.'.
//   --screenshot-framebuffer   Also save the raw 160x160 framebuffer (before the screen shader).
//   --test <file.rtt>          Play a scene (scene.rs, docs/scenes.md) in test mode and write --json, see
//                              functional_test.rs and docs/functional-tests-spec.md.
//   --json <path>              Where --test writes its results (default <file>.json).
//   --capture <marks>          --test captures at these marks, comma separated, each optionally +<ticks>
//                              (drown,drown+8), or 'all'. Saved next to the JSON as <mark>.<class>.png.
//   --screen                   Captures are the screen after the shaders (1000x800) instead of the 160x160
//                              framebuffer (pixel).
//   --region <x,y,w,h>         Crop captures to this framebuffer rectangle.
//   --state-every <n>          --test records the full state every n ticks (default 1).
//   --ticks-per-frame <n>      Ticks per window update (default 16 for --test, otherwise 1).
//   --record <file.rtt>        Record every press read from real devices into an input file, written on exit.
//                              Uses --seed (required), --start and --controllers like a test file.
//   --start title|lobby|round  Where tick 1 begins for --record (default lobby).
//   --controllers <n>          Players joined by --start round for --record (default 2).
//   --perf-log <path>          Write the debug events' timings (and entity counts) every 60 frames, see perf_log.rs.
//   --net <peer>               A networked game (net_game.rs): this window is that peer (0 is the coordinator).
//                              In the lobby: players join by pressing, up to 8 a window and 8 in all. --seed must
//                              match (default 'net').
//   --net-peers <a,b,..>       Every peer's address:port, the same in every window (default
//                              127.0.0.1:7000,127.0.0.1:7001).
//   --net-round                Straight into a round instead, once enough players have joined (bots can't board
//                              the lobby's raft yet). Must match in every window.
//   --net-device <device>      Only this device joins in this window: arrows, wasd, pad0..pad3 (pads reach every
//                              window on the PC; keys only the focused one). Default: any.
//   --net-bot                  A bot joins this window's game at the start.
//   --net-predicted-outcomes   Show who's alive, round ends and winners as predicted (they can be undone) instead
//                              of once they're committed (a few frames later).
//   --net-input-delay <frames> This window's presses apply this many frames later (others see them sooner).
//   --net-hops <mode>          How hops are drawn (hop_drawing.rs): constant (default: every hop on screen for its
//                              length, a late one's first half skipped and second half slowed), smooth (other
//                              windows' late hops over the time they have left), raw (as they are). Live: net_hops.
//   --net-delay-ms <ms>        Fake one-way latency on this window's link, both ways (so set it in one window:
//   --net-jitter-ms <ms>       the round trip is twice it), plus up to this much more per message,
//   --net-loss <0..1>          and this chance of losing each message. Live: net_lag, F3.
//   --net-loopback             The other peers are bots in this process (net_loopback.rs), linked by queues instead
//                              of UDP: one window, a networked game against bots, with the fake lag above. Implies
//                              --net 0; --net-peers only says how many peers (default 2). A --test scene that
//                              starts 'net' always plays this way.
//   -c <command>...            Console commands to run before the first tick, one per argument. Must be last.

#[cfg(feature = "publish")]
pub const PUBLISH: bool = true;
#[cfg(not(feature = "publish"))]
pub const PUBLISH: bool = false;

// Set for capture, test and record runs: clocks that would otherwise run in real time (the music) count
// ticks instead, so the same seed, inputs and tick numbers give identical runs.
static mut g_deterministic_clock: bool = false;

pub fn deterministic_clock() -> bool {
    unsafe { g_deterministic_clock }
}

pub fn set_deterministic_clock(value: bool) {
    unsafe { g_deterministic_clock = value; }
}

// Off in test mode: the keyboard and gamepads are not read, only scripted input reaches the game.
static mut g_real_input: bool = true;

pub fn real_input() -> bool {
    unsafe { g_real_input }
}

pub fn set_real_input(value: bool) {
    unsafe { g_real_input = value; }
}

// Off in test mode: settings, console history and the log file are neither read nor written.
static mut g_user_files: bool = true;

pub fn user_files() -> bool {
    unsafe { g_user_files }
}

pub fn set_user_files(value: bool) {
    unsafe { g_user_files = value; }
}

#[derive(Default, Debug)]
pub struct LaunchArgs {
    pub debug: bool,
    pub seed: Option<String>,
    pub screenshot_frames: Option<i64>,
    pub screenshot_interval: Option<i64>,
    pub screenshot_dir: String,
    pub screenshot_framebuffer: bool,
    pub test_file: Option<String>,
    pub json_path: Option<String>,
    pub capture: Option<String>,
    pub capture_screen: bool,
    pub capture_region: Option<(i32, i32, i32, i32)>,
    pub state_every: Option<i64>,
    pub ticks_per_frame: Option<i64>,
    pub record_file: Option<String>,
    pub start: Option<String>,
    pub controllers: Option<i64>,
    pub perf_log: Option<String>,
    pub net: Option<usize>,
    pub net_peers: Option<String>,
    pub net_device: Option<String>,
    pub net_bot: bool,
    pub net_round: bool,
    pub net_predicted_outcomes: bool,
    pub net_hops: Option<String>,
    pub net_input_delay: u32,
    pub net_delay_ms: u32,
    pub net_jitter_ms: u32,
    pub net_loss: f32,
    pub net_loopback: bool,
    pub commands: Vec<String>,
}

impl LaunchArgs {
    pub fn parse(args: &[String]) -> Self {
        let mut parsed = LaunchArgs {
            screenshot_dir: ".".to_owned(),
            ..Default::default()
        };

        let mut i = 1;
        while i < args.len() {
            let arg = args[i].as_str();
            let next = args.get(i + 1);

            if arg.eq_ignore_ascii_case("--debug") {
                parsed.debug = true;
            }
            else if PUBLISH {
                // Dev flags are ignored in publish builds.
            }
            else if arg.eq_ignore_ascii_case("-c") {
                for command in &args[(i + 1)..] {
                    parsed.commands.push(command.clone());
                }
                break;
            }
            else if arg.eq_ignore_ascii_case("--screenshot-framebuffer") {
                parsed.screenshot_framebuffer = true;
            }
            else if arg.eq_ignore_ascii_case("--seed") && next.is_some() {
                parsed.seed = Some(next.unwrap().clone());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--screenshot") && next.is_some() {
                parsed.screenshot_frames = parse_positive(arg, next.unwrap());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--screenshot-interval") && next.is_some() {
                parsed.screenshot_interval = parse_positive(arg, next.unwrap());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--screenshot-dir") && next.is_some() {
                parsed.screenshot_dir = next.unwrap().clone();
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--capture") && next.is_some() {
                parsed.capture = Some(next.unwrap().clone());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--screen") {
                parsed.capture_screen = true;
            }
            else if arg.eq_ignore_ascii_case("--region") && next.is_some() {
                parsed.capture_region = parse_region(next.unwrap());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--test") && next.is_some() {
                parsed.test_file = Some(next.unwrap().clone());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--perf-log") && next.is_some() {
                parsed.perf_log = Some(next.unwrap().clone());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--json") && next.is_some() {
                parsed.json_path = Some(next.unwrap().clone());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--state-every") && next.is_some() {
                parsed.state_every = parse_positive(arg, next.unwrap());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--ticks-per-frame") && next.is_some() {
                parsed.ticks_per_frame = parse_positive(arg, next.unwrap());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--record") && next.is_some() {
                parsed.record_file = Some(next.unwrap().clone());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--start") && next.is_some() {
                parsed.start = Some(next.unwrap().clone());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--net") && next.is_some() {
                match next.unwrap().parse::<usize>() {
                    Ok(peer) => parsed.net = Some(peer),
                    Err(_) => println!("Expected a peer number after --net, got '{}'", next.unwrap()),
                }
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--net-peers") && next.is_some() {
                parsed.net_peers = Some(next.unwrap().clone());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--net-device") && next.is_some() {
                parsed.net_device = Some(next.unwrap().clone());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--net-bot") {
                parsed.net_bot = true;
            }
            else if arg.eq_ignore_ascii_case("--net-round") {
                parsed.net_round = true;
            }
            else if arg.eq_ignore_ascii_case("--net-loopback") {
                parsed.net_loopback = true;
            }
            else if arg.eq_ignore_ascii_case("--net-predicted-outcomes") {
                parsed.net_predicted_outcomes = true;
            }
            else if arg.eq_ignore_ascii_case("--net-hops") && next.is_some() {
                parsed.net_hops = Some(next.unwrap().clone());
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--net-input-delay") && next.is_some() {
                match next.unwrap().parse::<u32>() {
                    Ok(frames) if frames <= 8 => parsed.net_input_delay = frames,
                    _ => println!("Expected 0 to 8 frames after --net-input-delay, got '{}'", next.unwrap()),
                }
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--net-delay-ms") && next.is_some() {
                parsed.net_delay_ms = parse_positive(arg, next.unwrap()).unwrap_or(0) as u32;
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--net-jitter-ms") && next.is_some() {
                parsed.net_jitter_ms = parse_positive(arg, next.unwrap()).unwrap_or(0) as u32;
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--net-loss") && next.is_some() {
                match next.unwrap().parse::<f32>() {
                    Ok(loss) if loss >= 0.0 && loss <= 1.0 => parsed.net_loss = loss,
                    _ => println!("Expected a chance 0 to 1 after --net-loss, got '{}'", next.unwrap()),
                }
                i += 1;
            }
            else if arg.eq_ignore_ascii_case("--controllers") && next.is_some() {
                parsed.controllers = parse_positive(arg, next.unwrap());
                i += 1;
            }
            else {
                println!("Ignoring unknown argument '{}'", arg);
            }

            i += 1;
        }

        parsed
    }

    // The networked game asked for, None if not (or the arguments don't make sense, which is logged).
    pub fn net_args(&self) -> Option<crate::net_game::NetArgs> {
        let local_peer = match self.net {
            Some(peer) => peer,
            None if self.net_loopback => 0,
            None => return None,
        };
        self.build_net_args(local_peer, self.net_loopback)
    }

    // The networked game for a test scene that starts 'net': always loopback, the other --net-* arguments as given.
    // A --test scene that starts 'net': against bots in this process, straight into a round (bots can't board the
    // lobby's raft yet).
    pub fn test_net_args(&self) -> Option<crate::net_game::NetArgs> {
        let local_peer = match self.net {
            Some(peer) => peer,
            None => 0,
        };
        let mut args = self.build_net_args(local_peer, true)?;
        args.round = true;
        Some(args)
    }

    fn build_net_args(&self, local_peer: usize, loopback: bool) -> Option<crate::net_game::NetArgs> {
        let peers_text = match self.net_peers.as_ref() {
            Some(text) => text.clone(),
            None => "127.0.0.1:7000,127.0.0.1:7001".to_owned(),
        };
        let mut peers = Vec::new();
        for part in peers_text.split(',') {
            match part.trim().parse::<std::net::SocketAddr>() {
                Ok(addr) => peers.push(addr),
                Err(_) => {
                    println!("Expected --net-peers address:port,address:port,.. got '{}'", part);
                    return None;
                }
            }
        }

        let device = match self.net_device.as_deref() {
            None => None,
            Some("arrows") => Some(crate::input::InputDevice::Arrows),
            Some("wasd") => Some(crate::input::InputDevice::Wasd),
            Some("pad0") => Some(crate::input::InputDevice::Pad(0)),
            Some("pad1") => Some(crate::input::InputDevice::Pad(1)),
            Some("pad2") => Some(crate::input::InputDevice::Pad(2)),
            Some("pad3") => Some(crate::input::InputDevice::Pad(3)),
            Some(other) => {
                println!("Expected --net-device arrows, wasd or pad0..pad3, got '{}'", other);
                return None;
            }
        };

        let hops = match self.net_hops.as_deref() {
            None => crate::hop_drawing::HopDrawing::Constant,
            Some(mode) => match crate::hop_drawing::HopDrawing::parse(mode) {
                Some(hops) => hops,
                None => {
                    println!("Expected --net-hops constant, smooth or raw, got '{}'", mode);
                    return None;
                }
            },
        };

        Some(crate::net_game::NetArgs {
            local_peer,
            peers,
            delay_ms : self.net_delay_ms,
            jitter_ms : self.net_jitter_ms,
            loss : self.net_loss,
            bot : self.net_bot,
            round : self.net_round,
            predicted_outcomes : self.net_predicted_outcomes,
            hops,
            input_delay : self.net_input_delay,
            device,
            loopback,
        })
    }

    pub fn ticks_per_frame(&self) -> i64 {
        if let Some(n) = self.ticks_per_frame {
            return n;
        }

        if self.test_file.is_some() {
            16
        }
        else {
            1
        }
    }

    pub fn should_capture(&self, tick: i64) -> bool {
        let Some(last) = self.screenshot_frames else {
            return false;
        };

        match self.screenshot_interval {
            Some(interval) => tick % interval == 0 || tick == last,
            None => tick == last,
        }
    }

    pub fn should_exit(&self, tick: i64) -> bool {
        match self.screenshot_frames {
            Some(last) => tick >= last,
            None => false,
        }
    }
}

// x,y,w,h with w and h positive.
fn parse_region(value: &str) -> Option<(i32, i32, i32, i32)> {
    let mut numbers = Vec::new();
    for part in value.split(',') {
        match part.trim().parse::<i32>() {
            Ok(n) => numbers.push(n),
            Err(_) => {
                println!("Expected --region x,y,w,h, got '{}'", value);
                return None;
            }
        }
    }
    if numbers.len() != 4 || numbers[2] <= 0 || numbers[3] <= 0 {
        println!("Expected --region x,y,w,h with a positive size, got '{}'", value);
        return None;
    }
    Some((numbers[0], numbers[1], numbers[2], numbers[3]))
}

fn parse_positive(flag: &str, value: &str) -> Option<i64> {
    match value.parse::<i64>() {
        Ok(x) if x > 0 => Some(x),
        _ => {
            println!("Expected a positive number after {}, got '{}'", flag, value);
            None
        }
    }
}
