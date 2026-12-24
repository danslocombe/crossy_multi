use std::{io::BufWriter, mem::MaybeUninit};

use crossy_multi_core::{crossy_ruleset::{CrossyRulesetFST, EndWinnerState, WINNER_TICKS}, ring_buffer::RingBuffer, DebugLogger, PlayerId, PlayerInputs};
use crossy_rollback::Timeline;

use crate::{console_lib::{AutocompleteHandler, Command, CommandSet, Console, LineType}, game::Game, player_local::Skin, Client};

pub struct QuakeConsoleLogger {
}

impl DebugLogger for QuakeConsoleLogger {
    fn log(&self, logline: &str) {
        write(logline.to_owned(), LineType::Info);
    }
}

pub fn info(s: &str) {
    write(s.to_owned(), LineType::Info);
}

pub fn big(s: &str) {
    write(s.to_owned(), LineType::Big);
}

pub fn err(s: &str) {
    write(format!("Error: {}", s), LineType::Error);
}

// Before init_console (and in tests) lines only go to stdout.
fn write(line: String, line_type: LineType) {
    unsafe {
        if g_console_initialized {
            g_console.assume_init_mut().write_with_type(line, line_type);
        }
        else {
            println!("{}", line);
        }
    }
}

static mut g_console: MaybeUninit<Console<Client>> = MaybeUninit::uninit();
static mut g_console_initialized: bool = false;

// Once it is, lines go to the console (and log.txt) instead of stdout.
pub fn initialized() -> bool {
    unsafe { g_console_initialized }
}

const LOG_FILE_MAX_BYTES: u64 = 1024 * 1024;

pub fn init_console() {
    let commands = vec![
        Command::new("help", Box::new(do_help)),
        Command::new("new", Box::new(do_new)),
        Command::new("exit", Box::new(do_exit)),
        Command::new("debug", Box::new(do_toggle_debug)),
        Command::new("skin", Box::new(do_set_skin)),
        Command::new("win", Box::new(do_win)),
        Command::new("flies", Box::new(do_flies)),
        Command::new("arena", Box::new(do_arena)),
        Command::new("min_players", Box::new(do_set_min_players)),
        Command::new("invincible", Box::new(do_invincible)),
        Command::new("glitch", Box::new(do_glitch)),
        Command::new("perf_dump", Box::new(do_perf_dump)),
        Command::new("restart", Box::new(do_restart)),
        Command::new("lobby", Box::new(do_lobby)),
        Command::new("start_recording", Box::new(do_start_recording)),
        Command::new("stop_recording", Box::new(do_stop_recording)),
        Command::new("sr", Box::new(do_stop_recording)),
        Command::new("add_player", Box::new(do_add_player)),
        Command::new("trailer_mode", Box::new(do_toggle_trailer_mode)),
        Command::new("game_config", Box::new(do_game_config)),
        Command::new("seed", Box::new(do_seed)),
        Command::new("dump_controllers", Box::new(do_dump_controllers)),
        Command::new("skip_title", Box::new(do_skip_title)),
        Command::new("start_round", Box::new(do_start_round)),
        Command::new("add_bot", Box::new(do_add_bot)),
        Command::new("goto", Box::new(do_goto)),
        Command::new("play", Box::new(do_play)),
        Command::new("stop", Box::new(do_stop)),
        Command::new("get", Box::new(do_get)),
        Command::new("set", Box::new(do_set)),
        Command::new("clear", Box::new(do_clear)),
        Command::new("panic", Box::new(do_panic)),
        Command::new("net", Box::new(do_net)),
        Command::new("net_lag", Box::new(do_net_lag)),
        Command::new("net_outage", Box::new(do_net_outage)),
        Command::new("net_stop", Box::new(do_net_stop)),
        Command::new("net_bot", Box::new(do_net_bot)),
        Command::new("net_device", Box::new(do_net_device)),
        Command::new("net_host", Box::new(do_net_host)),
        Command::new("net_join", Box::new(do_net_join)),
        Command::new("net_leave", Box::new(do_net_leave)),
        Command::new("menu", Box::new(do_menu)),
    ];

    let command_set = CommandSet {
        commands,
        autocomplete_handlers: vec![
            AutocompleteHandler {
                name: "skin".to_owned(),
                lambda: autocomplete_skin,
            },
            AutocompleteHandler {
                name: "goto".to_owned(),
                lambda: autocomplete_scene,
            },
            AutocompleteHandler {
                name: "play".to_owned(),
                lambda: autocomplete_scene,
            },
            AutocompleteHandler {
                name: "net_lag".to_owned(),
                lambda: autocomplete_net_lag,
            },
            AutocompleteHandler {
                name: "net_bot".to_owned(),
                lambda: autocomplete_on_off,
            },
            AutocompleteHandler {
                name: "net_device".to_owned(),
                lambda: autocomplete_net_device,
            },
        ],
    };

    // Test runs leave the console history and log alone (output still goes to stdout).
    let mut console = if crate::launch_args::user_files() {
        let storage_root = crate::settings::storage_root();
        _ = std::fs::create_dir_all(&storage_root);

        let mut console = Console::new_with_file(command_set, format!("{}/console.history", storage_root));
        let log_file = format!("{}/log.txt", storage_root);
        // Every run appends to the log: past a size it starts again, so it doesn't grow forever.
        if let Ok(meta) = std::fs::metadata(&log_file) {
            if meta.len() > LOG_FILE_MAX_BYTES {
                _ = std::fs::remove_file(&log_file);
            }
        }
        console.output_log_file = Some(log_file);
        console
    }
    else {
        Console::new(command_set)
    };
    console.write_with_type("===================================".to_owned(), LineType::Info);
    console.write_with_type("Road Toads - startup".to_owned(), LineType::Info);
    console.write_with_type("===================================".to_owned(), LineType::Info);

    unsafe {
        g_console = MaybeUninit::new(console);
        g_console_initialized = true;
    }
}

// For -c commands at startup.
pub fn run_command(command: &str, client: &mut Client) {
    info!("Running command '{}'", command);
    unsafe {
        if let Err(e) = g_console.assume_init_ref().command_set.run(command.to_owned(), client) {
            err(&e);
        }
    }
}

pub fn toggle_open() {
    unsafe {
        g_console.assume_init_mut().toggle_open();
    }
}

pub fn eating_input() -> bool {
    unsafe {
        g_console.assume_init_ref().eating_input()
    }
}

pub fn tick(client: &mut Client) {
    let keys = crate::console_lib::collect_keys_for_text_input();
    unsafe {
        g_console.assume_init_mut().tick(client, &keys);
    }
}

pub fn draw(client: &Client) {
    unsafe {
        g_console.assume_init_mut().draw(client.debug);
    }
}

// Appends new lines to the log file, once per frame.
pub fn flush() {
    unsafe {
        g_console.assume_init_mut().flush();
    }
}

fn do_help(args: &[&str], _client: &mut Client) {
    if (args.len() != 0) {
        err!("Expected no arguments to help, got {}", args.len());
        return;
    }

    let mut names = Vec::new();
    unsafe {
        for command in g_console.assume_init_ref().command_set.commands.iter() {
            names.push(command.name.as_str());
        }
    }

    info!("Commands: {}", names.join(", "));
}

// For checking crash handling, e.g. that functional tests still write their JSON.
fn do_panic(args: &[&str], _client: &mut Client) {
    panic!("panic command: {}", args.join(" "));
}

// Config variants, see AGENTS.md. 'get' lists them all.
fn do_get(args: &[&str], _client: &mut Client) {
    if (args.len() == 0) {
        crate::config::dump_variants();
        return;
    }

    if (args.len() != 1) {
        err!("Expected zero or one arguments to get, eg 'get key', got {}", args.len());
        return;
    }

    if let Some(value) = crate::config::try_get_variant(args[0])
    {
        info!("{} = {}", args[0], value);
    }
    else {
        info!("{} is not defined", args[0]);
    }
}

fn do_set(args: &[&str], _client: &mut Client) {
    if (!(args.len() == 1 || args.len() == 2)) {
        err!("Expected one or two arguments to set, eg 'set key' or 'set key value', got {}", args.len());
        return;
    }

    let value = if args.len() == 1 {
        "true"
    }
    else {
        args[1]
    };

    crate::config::set_variant(args[0], value, true);
}

fn do_clear(args: &[&str], _client: &mut Client) {
    if (args.len() != 1) {
        err!("Expected one argument to clear, eg 'clear key', got {}", args.len());
        return;
    }

    crate::config::clear_variant(args[0], true);
}

// Networked games (--net, net_game.rs). These change this window's behaviour; net_lag and net_outage act on both
// directions of its link, so one window can set the whole connection.

fn complete_from(options: &[&str], args: &[&str]) -> Vec<String> {
    let last = match args.last() {
        Some(last) => last.to_lowercase(),
        None => String::new(),
    };
    let mut completions = Vec::new();
    for option in options {
        if option.starts_with(&last) {
            completions.push(option.to_string());
        }
    }
    completions
}

fn autocomplete_net_lag(args: &[&str]) -> Vec<String> {
    complete_from(&["off", "30", "60", "100", "150"], args)
}

fn autocomplete_on_off(args: &[&str]) -> Vec<String> {
    complete_from(&["on", "off"], args)
}

fn autocomplete_net_device(args: &[&str]) -> Vec<String> {
    complete_from(&["any", "arrows", "wasd", "pad0", "pad1", "pad2", "pad3"], args)
}

// For commands that change the game in place: a networked game's peers wouldn't know, and would go on without it.
fn local_timeline<'a>(game: &'a mut Game, command: &str) -> Option<&'a mut Timeline> {
    let timeline = game.local_mut();
    if timeline.is_none() {
        err!("{}: local games only", command);
    }
    timeline
}

fn not_networked() {
    err!("Not a networked game: launch with --net 0 and --net 1 (or the net_local.bat script)");
}

// menu [on|off]: open or close the menu (Escape's), for scenes: at 300 menu on.
fn do_menu(args: &[&str], client: &mut Client) {
    let open = match args.first().copied() {
        None => client.pause.is_none(),
        Some("on") => true,
        Some("off") => false,
        Some(_) => {
            err!("Usage: menu [on|off]");
            return;
        }
    };
    if !open {
        client.pause = None;
        return;
    }
    if client.title_screen.is_some() {
        err!("menu: not on the title screen");
        return;
    }
    // The menu stops a local game and its count of ticks, so a test would never get to its end.
    if crate::functional_test::running() && !client.session.game.is_online() {
        err!("menu: in a test, networked games only");
        return;
    }
    client.open_menu();
}

// net: how the networked game's going, and how it's set up.
fn do_net(_args: &[&str], client: &mut Client) {
    let Some(net) = client.session.game.net() else {
        not_networked();
        return;
    };
    info!("{}", net.status_line());
    info!("net: {}; {} bots in this window",
        net.conditions_text(),
        client.session.player_input_controller.bots().len());
    info!("net: net_host [port] [advertise_addr] | net_join <addr:port> | net_leave | net_lag <ms> [jitter ms] [loss %] | net_lag off | net_outage [seconds] | net_stop <peer> [seconds] (loopback) | net_bot on|off | net_device any|arrows|wasd|pad0..pad3 | F2 status line | F3 lag presets");
}

// net_lag <ms> [jitter ms] [loss %]: fake one-way delay on this window's link, both ways. net_lag off.
fn do_net_lag(args: &[&str], client: &mut Client) {
    let Some(net) = client.session.game.net_mut() else {
        not_networked();
        return;
    };
    if args.is_empty() {
        info!("net: {}", net.conditions_text());
        return;
    }
    if args.len() > 3 {
        err!("Usage: net_lag <ms> [jitter ms] [loss %], or net_lag off");
        return;
    }
    if args[0].eq_ignore_ascii_case("off") {
        net.set_lag(0, 0, 0.0);
        return;
    }

    let mut numbers = [0.0f32; 3];
    for i in 0..args.len() {
        match args[i].parse::<f32>() {
            Ok(x) if x >= 0.0 => numbers[i] = x,
            _ => {
                err!("Could not read '{}': net_lag <ms> [jitter ms] [loss %]", args[i]);
                return;
            }
        }
    }
    let jitter = if args.len() >= 2 { numbers[1] } else { numbers[0] / 4.0 };
    net.set_lag(numbers[0] as u32, jitter as u32, (numbers[2] / 100.0).min(1.0));
}

// net_outage [seconds]: lose everything both ways for a while (default 2s).
fn do_net_outage(args: &[&str], client: &mut Client) {
    let Some(net) = client.session.game.net_mut() else {
        not_networked();
        return;
    };
    let mut seconds = 2.0;
    if args.len() == 1 {
        match args[0].parse::<f32>() {
            Ok(x) if x > 0.0 => seconds = x,
            _ => {
                err!("Usage: net_outage [seconds]");
                return;
            }
        }
    }
    net.outage(seconds);
}

// net_stop <peer> [seconds]: with --net-loopback (and in networked scenes), a bot's peer stops dead after this long
// (default at once), as if its machine had crashed: the coordinator removes it after the disconnect timeout.
fn do_net_stop(args: &[&str], client: &mut Client) {
    let Some(net) = client.session.game.net_mut() else {
        not_networked();
        return;
    };
    let usage = "Usage: net_stop <peer> [seconds]";
    if args.is_empty() || args.len() > 2 {
        err!("{}", usage);
        return;
    }
    let peer = match args[0].parse::<usize>() {
        Ok(peer) => peer,
        Err(_) => {
            err!("{}", usage);
            return;
        }
    };
    let mut seconds = 0.0;
    if args.len() == 2 {
        match args[1].parse::<f32>() {
            Ok(x) if x >= 0.0 => seconds = x,
            _ => {
                err!("{}", usage);
                return;
            }
        }
    }
    match net.stop_loopback_peer(peer, seconds) {
        Ok(()) => {
            info!("net: peer {} stops in {}s", peer, seconds);
        }
        Err(e) => {
            err!("net_stop: {}", e);
        }
    }
}

// net_bot on|off: a bot drives this window's first player (its device stays bound: don't press while watching), or
// stops (no argument: switch). With no player in this window yet, on has a bot join.
fn do_net_bot(args: &[&str], client: &mut Client) {
    let Some(net) = client.session.game.net() else {
        not_networked();
        return;
    };
    let mut player = None;
    for (id, _) in client.committed().player_states.iter() {
        if net.is_local(id) && player.is_none() {
            player = Some(id);
        }
    }
    let Some(player) = player else {
        match client.session.player_input_controller.add_bot(client.session.game.predicted()) {
            Some(id) => {
                info!("net: a bot joins as {:?}", id);
            }
            None => {
                err!("net: no room for a bot");
            }
        }
        return;
    };
    let on = match args.first() {
        Some(arg) if arg.eq_ignore_ascii_case("on") => true,
        Some(arg) if arg.eq_ignore_ascii_case("off") => false,
        Some(_) => {
            err!("Usage: net_bot [on|off]");
            return;
        }
        None => !client.session.player_input_controller.has_bot(player),
    };

    if on {
        if !client.session.player_input_controller.has_bot(player) {
            client.session.player_input_controller.bind_bot(player, &mut client.scene.world.entities.players);
        }
        info!("net: a bot drives {:?}", player);
    }
    else {
        client.session.player_input_controller.unbind_bot(player, &mut client.scene.world.entities.players);
        info!("net: the bot's stopped driving {:?}", player);
    }
}

// net_device any|arrows|wasd|pad0..pad3: only this device joins in this window.
fn do_net_device(args: &[&str], client: &mut Client) {
    if !client.session.game.is_online() {
        not_networked();
        return;
    }
    if args.len() > 1 {
        err!("Usage: net_device any|arrows|wasd|pad0..pad3");
        return;
    }
    let Some(arg) = args.first() else {
        let current = client.session.player_input_controller.only_device;
        if let Some(device) = current {
            info!("net: only {:?} joins in this window", device);
        }
        else {
            info("net: any device joins in this window");
        }
        return;
    };
    let word = arg.to_lowercase();
    let device = match word.as_str() {
        "any" => None,
        "arrows" => Some(crate::input::InputDevice::Arrows),
        "wasd" => Some(crate::input::InputDevice::Wasd),
        "pad0" => Some(crate::input::InputDevice::Pad(0)),
        "pad1" => Some(crate::input::InputDevice::Pad(1)),
        "pad2" => Some(crate::input::InputDevice::Pad(2)),
        "pad3" => Some(crate::input::InputDevice::Pad(3)),
        _ => {
            err!("Usage: net_device any|arrows|wasd|pad0..pad3 (got '{}')", arg);
            return;
        }
    };
    client.session.player_input_controller.only_device = device;
    if let Some(device) = device {
        info!("net: only {:?} joins in this window", device);
    }
    else {
        info("net: any device joins in this window");
    }
}

// net_host [port] [advertise_addr]: promote the current local game to a networked host on UDP.
fn do_net_host(args: &[&str], client: &mut Client) {
    if args.len() > 2 {
        err!("Usage: net_host [port] [advertise_addr]");
        return;
    }
    let mut port : u16 = 7000;
    if let Some(arg) = args.first() {
        match arg.parse::<u16>() {
            Ok(p) => port = p,
            Err(_) => {
                err!("Could not parse '{}' as a port", arg);
                return;
            }
        }
    }
    let advertised = if let Some(arg) = args.get(1) {
        match arg.parse::<std::net::SocketAddr>() {
            Ok(addr) => addr,
            Err(_) => {
                err!("Could not parse '{}' as advertise_addr (ip:port)", arg);
                return;
            }
        }
    }
    else {
        std::net::SocketAddr::from(([127, 0, 0, 1], port))
    };
    let bind_addr = std::net::SocketAddr::from(([0, 0, 0, 0], port));
    let socket = match std::net::UdpSocket::bind(bind_addr) {
        Ok(socket) => socket,
        Err(e) => {
            err!("Could not bind {}: {}", bind_addr, e);
            return;
        }
    };
    if let Err(e) = socket.set_nonblocking(true) {
        err!("Could not make the socket non-blocking: {}", e);
        return;
    }
    match client.promote_to_net_host(socket, advertised) {
        Ok(()) => {
            info!("net: hosted; others can net_join {}", advertised);
        }
        Err(e) => {
            err!("net_host: {}", e);
        }
    }
}

// net_join <addr:port>: start an async join handshake with a host.
fn do_net_join(args: &[&str], client: &mut Client) {
    if args.len() != 1 {
        err!("Usage: net_join <addr:port>");
        return;
    }
    let host_addr = match args[0].parse::<std::net::SocketAddr>() {
        Ok(addr) => addr,
        Err(_) => {
            err!("Could not parse '{}' as addr:port", args[0]);
            return;
        }
    };
    let bind_addr = std::net::SocketAddr::from(([0, 0, 0, 0], 0));
    let socket = match std::net::UdpSocket::bind(bind_addr) {
        Ok(socket) => socket,
        Err(e) => {
            err!("Could not bind a client socket: {}", e);
            return;
        }
    };
    if let Err(e) = socket.set_nonblocking(true) {
        err!("Could not make the socket non-blocking: {}", e);
        return;
    }
    match client.begin_join_net(socket, host_addr) {
        Ok(()) => {}
        Err(e) => {
            err!("net_join: {}", e);
        }
    }
}

fn do_net_leave(_args: &[&str], client: &mut Client) {
    let pending = client.pending_net.is_some();
    let online = client.session.game.is_online();
    if !pending && !online {
        err!("Not in a networked session or join");
        return;
    }
    client.leave_net_session();
}

fn autocomplete_skin(args: &[&str]) -> Vec<String> {
    let Some(last) = args.last() else {
        return Vec::new();
    };

    let mut completions = Vec::new();
    for skin in crossy_multi_core::skin::ALL_SKINS {
        let name = format!("{:?}", skin).to_lowercase();
        if name.contains(&last.to_lowercase()) {
            completions.push(name);
        }
    }

    completions
}

fn do_new(args: &[&str], client: &mut Client) {
    if (args.len() > 1) {
        err!("Expected 0 or 1 argument to new, got {}", args.len());
        info("Usage: new");
        info("Usage: new some_seed");
        return;
    }

    let mut seed = String::default();
    if args.len() == 1 {
        seed = args[0].to_owned();
    }
    else {
        seed = format!("seed_{}", 10);
    }

    big!("New Level Seed '{}'", seed);
    client.goto_loby_seed(&seed, Some(true));
}

fn do_toggle_debug(args: &[&str], client: &mut Client) {
    if (args.len() > 0) {
        err!("Expected no arguments to 'debug' got {}", args.len());
        return;
    }

    client.debug = !client.debug;

    if client.debug {
        big("Debug mode");
    }
    else {
        big("Disabling debug mode");
    }
}

fn do_set_skin(args: &[&str], client: &mut Client) {
    if (args.len() != 1 && args.len() != 2) {
        err!("Expected one or two arguments to 'skin' got {}", args.len());
        return;
    }

    let mut player_id = crossy_rollback::player_id(crossy_rollback::COORDINATOR, 0);

    if (args.len() == 2) {
        if let Ok(id) = args[0].parse() {
            player_id = PlayerId(id);
        }
        else {
            err!("Could not parse {} as a PlayerId (u8)", args[0]);
            return;
        }
    }

    let mut skin = Skin::default();
    if let Some(s) = crate::player_local::parse_skin(args.last().unwrap()) {
        skin = Skin::from_enum(s);
    }
    else {
        err!("Could not parse {} as a Skin", args.last().unwrap());
        return;
    }

    // Skins are game state: changed in place in a local game (a dev tool: it can't be replayed), not online.
    let Some(timeline) = local_timeline(&mut client.session.game, "skin") else {
        return;
    };
    if let Some(player) = timeline.top_state_mut_unsafe().player_states.get_mut(player_id) {
        player.skin = skin.player_skin;
    }
    else {
        err!("Could not find player with PlayerId {}", player_id.0);
    }
}

// flies [players] [bots]: from the lobby, everyone into the flies minigame (core's flies.rs, docs/flies.md). With a
// number, first joins players bound to arrows, wasd, pad0.. until there are that many (as start_round), then that many
// bots (core's bot/flies.rs): flies 1 3 is you on the arrows against three bots. Local games only (it
// sets the state: nothing else would know).
fn do_flies(args: &[&str], client: &mut Client) {
    let Some(timeline) = local_timeline(&mut client.session.game, "flies") else {
        return;
    };
    if !matches!(timeline.top_state().rules_state.fst, CrossyRulesetFST::Lobby { .. }) {
        err!("flies: only from the lobby");
        return;
    }
    let mut player_count = 0;
    let mut bot_count = 0;
    if args.len() > 2 {
        err!("Usage: flies [players] [bots]");
        return;
    }
    if let Some(arg) = args.first() {
        match arg.parse::<usize>() {
            Ok(count) if count <= crate::input::JOIN_ORDER.len() => player_count = count,
            _ => {
                err!("Usage: flies [players] [bots]");
                return;
            }
        }
    }
    if let Some(arg) = args.get(1) {
        match arg.parse::<usize>() {
            Ok(count) if count <= 8 => bot_count = count,
            _ => {
                err!("Usage: flies [players] [bots]");
                return;
            }
        }
    }

    // Players to join first: bound to devices in join order, then the bots, joined by a tick.
    if player_count > 0 || bot_count > 0 {
        for device in crate::input::JOIN_ORDER {
            if timeline.top_state().player_states.count_populated() + client.session.player_input_controller.pending_join_count() >= player_count {
                break;
            }
            client.session.player_input_controller.join(device, timeline.top_state());
        }
        for _ in 0..bot_count {
            if client.session.player_input_controller.add_bot(timeline.top_state()).is_none() {
                err!("flies: the game's full");
                break;
            }
        }
        let mut inputs = PlayerInputs::default();
        client.session.player_input_controller.take_pending_joins(&mut inputs);
        timeline.tick(inputs);
    }
    if timeline.top_state().player_states.count_populated() == 0 {
        err!("flies: nobody's joined");
        return;
    }

    client.title_screen = None;
    client.pause = None;
    let mut state = timeline.top_state().clone();
    state.rules_state.fst = crossy_multi_core::flies::start(&mut state.player_states, timeline.map());
    // Shown as the top state, which generates the arena's rows before anything reads them.
    timeline.show_state(&state);
    info!("flies");
}

// arena [file]: from the lobby, the flies arena to play: a picture in a file (as core's ARENA_LAYOUT: a line a row, lines
// starting // left out; the path from where the game runs, e.g. core/tests/arenas/test.txt, the tests' arena), or with
// none, the game's own (ARENA_LAYOUT). Local games only.
fn do_arena(args: &[&str], client: &mut Client) {
    let Some(timeline) = local_timeline(&mut client.session.game, "arena") else {
        return;
    };
    if !matches!(timeline.top_state().rules_state.fst, CrossyRulesetFST::Lobby { .. }) {
        err!("arena: only from the lobby");
        return;
    }
    if args.len() > 1 {
        err!("Usage: arena [file]");
        return;
    }
    let layout = match args.first() {
        None => crossy_multi_core::map::arena::arena_layout().clone(),
        Some(path) => {
            let text = match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(e) => {
                    err!("arena: can't read {}: {}", path, e);
                    return;
                }
            };
            match crossy_multi_core::map::arena::read_text(&text) {
                Ok(layout) => layout,
                Err(e) => {
                    err!("arena: {}: {}", path, e);
                    return;
                }
            }
        }
    };
    timeline.map_mut_unsafe().set_arena_layout(layout);
    match args.first() {
        Some(path) => {
            info!("arena: {}", path);
        }
        None => {
            info!("arena: the game's own");
        }
    }
}

fn do_win(args: &[&str], client: &mut Client) {
    if (args.len() > 1) {
        err!("Expected zero or one arguments to 'win' got {}", args.len());
        return;
    }

    let mut player_id = crossy_rollback::player_id(crossy_rollback::COORDINATOR, 0);

    if (args.len() == 1) {
        if let Ok(id) = args[0].parse() {
            player_id = PlayerId(id);
        }
        else {
            err!("Could not parse {} as a PlayerId (u8)", args[0]);
            return;
        }
    }

    let state = CrossyRulesetFST::EndWinner(EndWinnerState {
        winner_id: player_id,
        remaining_ticks: WINNER_TICKS,
    });

    let Some(timeline) = local_timeline(&mut client.session.game, "win") else {
        return;
    };
    let top = timeline.top_state_mut_unsafe();
    top.rules_state.fst = state;
    crossy_multi_core::crossy_ruleset::set_winner_screen_play(&mut top.player_states, player_id);
}

fn do_set_min_players(args: &[&str], client: &mut Client) {
    if (args.len() != 1) {
        err!("Expected one arguments to 'min_players' got {}", args.len());
        return;
    }

    if let Ok(min_count) = args[0].parse() {
        let Some(timeline) = local_timeline(&mut client.session.game, "min_players") else {
            return;
        };
        info!("Setting min_count to {}", min_count);
        timeline.top_state_mut_unsafe().rules_state.config.minimum_players = min_count;
    }
    else {
        err!("Could not parse {} as a number", args[0]);
    }
}

// invincible [on|off]: nobody dies (no cars, rivers or falling off the screen) and nothing blocks (but the screen's
// edges), for scripted long runs.
// Changes the round's rules, so only for dev and profiling.
fn do_invincible(args: &[&str], client: &mut Client) {
    let on = match args.first() {
        None => true,
        Some(&"on") | Some(&"true") => true,
        Some(&"off") | Some(&"false") => false,
        Some(other) => {
            err!("Expected on or off, got '{}'", other);
            return;
        }
    };
    let Some(timeline) = local_timeline(&mut client.session.game, "invincible") else {
        return;
    };
    timeline.top_state_mut_unsafe().rules_state.config.invincible = on;
    info!("Invincible {}", if on { "on" } else { "off" });
}

// glitch <tear 0..1> [palette_scramble count]: trigger the glitch pass (torn bands, palette scramble), which
// screenshake and whiteout set. Ported from Crunda's console.
fn do_glitch(args: &[&str], client: &mut Client) {
    if args.is_empty() || args.len() > 2 {
        info!("Usage: glitch <tear 0..1> [palette_scramble count]");
        info!("e.g. glitch 1 90");
        return;
    }

    let Ok(tear) = args[0].parse::<f32>() else {
        err!("Could not parse {} as a number", args[0]);
        return;
    };

    let mut palette_scramble = 0.0;
    if args.len() == 2 {
        let Ok(x) = args[1].parse::<f32>() else {
            err!("Could not parse {} as a number", args[1]);
            return;
        };
        palette_scramble = x;
    }

    client.ui.visual_effects.tear = tear;
    client.ui.visual_effects.palette_scramble = palette_scramble;
}

// perf_dump [path]: the debug events' per-block timings (mean over the last 128 and 32 frames, max, last) and
// each block's recent series, as CSV. Ported from Crunda's console.
fn do_perf_dump(args: &[&str], _client: &mut Client) {
    use std::io::Write;
    if args.len() > 1 {
        err!("Expected zero or one arguments to perf_dump, got {}", args.len());
        info("Usage: perf_dump [path]");
        return;
    }

    let path = match args.first() {
        Some(p) => p.to_string(),
        None => "perf_dump.csv".to_owned(),
    };
    let analysis = crate::analysis();

    let Ok(mut file) = std::fs::File::create(&path) else {
        err!("Failed to create file '{}'", path);
        return;
    };

    let _ = writeln!(file, "name,mean_128_ms,mean_32_ms,max_ms,last_ms,guid");
    for bucket in analysis.buckets.iter() {
        let mean_128 = bucket.mean_over(128) * 1000.0;
        let mean_32 = bucket.mean_over(32) * 1000.0;
        let max = bucket.max() * 1000.0;
        let last = bucket.last() * 1000.0;
        let _ = writeln!(file, "{},{:.4},{:.4},{:.4},{:.4},{}", bucket.name, mean_128, mean_32, max, last, bucket.guid);
    }

    // Also each bucket's raw series.
    let _ = writeln!(file);
    for bucket in analysis.buckets.iter() {
        let _ = writeln!(file, "# raw: {}", bucket.name);
        for i in 0..bucket.series.ring_buffer.size() {
            let val = bucket.series.ring_buffer.get(-(i as i32));
            let _ = writeln!(file, "{},{:.6}", i, val * 1000.0);
        }
        let _ = writeln!(file);
    }

    info!("Perf dump written to '{}'", path);
}

fn do_restart(args: &[&str], client: &mut Client) {
    if (args.len() > 0) {
        err!("Expected zero arguments to 'restart' got {}", args.len());
        return;
    }

    let seed = client.seed.clone();
    big!("Restarting, preserving seed '{}'", seed);
    client.goto_loby_seed(&seed, None);
}

fn do_lobby(args: &[&str], client: &mut Client) {
    if (args.len() > 1) {
        err!("Expected 0 or 1 argument to lobby, got {}", args.len());
        return;
    }

    let mut seed = String::default();
    if args.len() == 1 {
        seed = args[0].to_owned();
    }
    else {
        seed = crate::shitty_rand_seed();
    }

    big!("Lobby with Seed '{}'", seed);
    client.goto_loby_seed(&seed, Some(false));
}

fn do_exit(args: &[&str], client: &mut Client) {
    if (args.len() != 0) {
        err!("Expected zero 'exit' got {}", args.len());
        return;
    }

    big!("Shutting down..");

    client.exit = true;
}

fn do_skip_title(args: &[&str], client: &mut Client) {
    if (args.len() != 0) {
        err!("Expected no arguments to skip_title, got {}", args.len());
        return;
    }

    client.title_screen = None;
}

// A player count 1..=JOIN_ORDER.len(), or an error logged.
fn parse_player_count(arg: &str) -> Option<usize> {
    match arg.parse::<usize>() {
        Ok(count) if count >= 1 && count <= crate::input::JOIN_ORDER.len() => Some(count),
        _ => {
            err!("Could not parse '{}' as a player count 1..={}", arg, crate::input::JOIN_ORDER.len());
            None
        }
    }
}

// add_bot [count]: joins players driven by bots (core's bot.rs). They play rounds; in the lobby they stand still, so
// start a game with start_round (e.g. add_bot 3, then start_round 1 to join yourself on the arrows).
fn do_add_bot(args: &[&str], client: &mut Client) {
    if (args.len() > 1) {
        err!("Usage: add_bot [count]");
        return;
    }

    let mut count = 1;
    if args.len() == 1 {
        match parse_player_count(args[0]) {
            Some(c) => count = c,
            None => return,
        }
    }

    for _ in 0..count {
        match client.session.player_input_controller.add_bot(client.session.game.predicted()) {
            Some(player_id) => {
                info!("Added bot {:?}", player_id);
            }
            None => {
                err!("Could not add a bot, the game is full");
                return;
            }
        }
    }
}

// Joins players bound to arrows, wasd, pad0.. then runs the simulation with no inputs
// (lobby bypassed) until the round starts. Skips the title, lobby and countdown.
fn do_start_round(args: &[&str], client: &mut Client) {
    if (args.len() > 1) {
        err!("Usage: start_round [player_count]");
        return;
    }

    let mut player_count = 2;
    if args.len() == 1 {
        match parse_player_count(args[0]) {
            Some(count) => player_count = count,
            None => return,
        }
    }

    start_round(client, player_count);
}

fn start_round(client: &mut Client, player_count: usize) {
    let Some(timeline) = local_timeline(&mut client.session.game, "start_round") else {
        return;
    };
    client.title_screen = None;
    client.pause = None;

    if !matches!(timeline.top_state().rules_state.fst, CrossyRulesetFST::Lobby { .. }) {
        err!("start_round only works from the lobby, use 'lobby' first");
        return;
    }

    // Players already in, and joins asked for (add_bot) that the first tick below makes.
    for device in crate::input::JOIN_ORDER {
        if timeline.top_state().player_states.count_populated() + client.session.player_input_controller.pending_join_count() >= player_count {
            break;
        }

        client.session.player_input_controller.join(device, timeline.top_state());
    }

    let joined = timeline.top_state().player_states.count_populated() + client.session.player_input_controller.pending_join_count();
    let config = &mut timeline.top_state_mut_unsafe().rules_state.config;
    let prev_bypass_lobby = config.bypass_lobby;
    config.bypass_lobby = true;
    if (config.minimum_players as usize > joined) {
        info!("Lowering min_players from {} to {}", config.minimum_players, joined);
        config.minimum_players = joined as u8;
    }

    // Raft departure plus the intro countdown is ~600 ticks.
    let mut ticks = 0;
    while !matches!(timeline.top_state().rules_state.fst, CrossyRulesetFST::Round(_)) {
        if ticks > 5000 {
            err!("start_round: round did not start after {} ticks", ticks);
            break;
        }

        let mut inputs = PlayerInputs::default();
        client.session.player_input_controller.take_pending_joins(&mut inputs);
        timeline.tick(inputs);
        ticks += 1;
    }

    timeline.top_state_mut_unsafe().rules_state.config.bypass_lobby = prev_bypass_lobby;
    info!("start_round: {} players, round started after {} ticks", joined, ticks);
}

// goto: lists the scenes. goto <scene>: restarts on it. goto <scene> <mark>[+N]: restarts and replays its inputs as
// fast as possible to that moment, then you have control. See docs/scenes.md.
fn do_goto(args: &[&str], client: &mut Client) {
    if args.is_empty() {
        info("Usage: goto <scene> [<mark>[+ticks]]");
        list_scenes();
        return;
    }
    if args.len() > 2 {
        err!("Usage: goto <scene> [<mark>[+ticks]]");
        return;
    }

    let mark = if args.len() == 2 { Some(args[1]) } else { None };
    if let Err(e) = crate::scene::goto(client, args[0], mark) {
        err(&e);
    }
}

// play <scene>: restarts on it and plays its inputs at real speed, then you have control. stop ends it early.
fn do_play(args: &[&str], client: &mut Client) {
    if args.len() != 1 {
        info("Usage: play <scene>");
        list_scenes();
        return;
    }

    if let Err(e) = crate::scene::play(client, args[0]) {
        err(&e);
    }
}

fn do_stop(args: &[&str], client: &mut Client) {
    if !args.is_empty() {
        err!("Expected no arguments to 'stop', got {}", args.len());
        return;
    }
    if !crate::scene::playing() {
        info("Nothing playing");
        return;
    }
    crate::scene::stop(client);
}

// Each scene with its marks.
fn list_scenes() {
    let names = crate::scene::scene_names();
    if names.is_empty() {
        info!("No scenes in {}", crate::scene::scenes_dir());
        return;
    }
    for name in names.iter() {
        match crate::scene::find(name) {
            Ok(scene) => {
                info!("  {} ({}, {} start) marks: {}", name, scene.seed, scene.start.name(), crate::scene::mark_names(&scene.marks));
            },
            Err(e) => {
                err(&e);
            },
        }
    }
}

// Scene names, then the marks of the scene named before them.
fn autocomplete_scene(args: &[&str]) -> Vec<String> {
    let Some(last) = args.last() else {
        return Vec::new();
    };

    let mut completions = Vec::new();
    if args.len() <= 1 {
        for name in crate::scene::scene_names() {
            if name.contains(&last.to_lowercase()) {
                completions.push(name);
            }
        }
        return completions;
    }

    if let Ok(scene) = crate::scene::find(args[0]) {
        for mark in scene.marks.iter() {
            if mark.name.contains(last) {
                completions.push(mark.name.clone());
            }
        }
    }
    completions
}

fn do_start_recording(args: &[&str], client: &mut Client) {
    if (args.len() != 1) {
        err!("Expected one arguments to start_recording, got {}", args.len());
        return;
    }

    client.recording_gif_name = args[0].to_owned();
    client.recording_gif = true;

    info!("Recording to {}", args[0]);
    info!("Use 'sr' or 'stop_recording' to stop");
}

fn do_stop_recording(args: &[&str], client: &mut Client) {
    if (args.len() != 0) {
        err!("Expected no arguments to stop_recording, got {}", args.len());
        return;
    }

    std::fs::create_dir_all(&format!("gifs/{}", &client.recording_gif_name)).unwrap();

    // Find first frame populated
    let mut first_frame_index = -(client.frame_ring_buffer.size() as i32 - 1);
    while (client.frame_ring_buffer.get(first_frame_index).is_none()) {
        first_frame_index += 1;
        if (first_frame_index >= 0) {
            break;
        }
    }

    let mut buffer = Vec::new();

    let mut i : i32 = first_frame_index;
    let mut frame_id_to_write: i32 = 0;
    while let Some(frame) = client.frame_ring_buffer.get(i) {
        if (i.abs() as usize >= client.frame_ring_buffer.size()) {
            break;
        }

        let name = format!("gifs/{}/frame_{:04}.png", &client.recording_gif_name, frame_id_to_write.abs());

        {
            buffer.clear();
            image_data_to_png(frame, 160, 160, &mut buffer);
            info!("Writing {}", name);
            std::fs::write(name, &buffer).unwrap();
            //zip_maker.write_all(&buffer[..]).unwrap();
        }

        i += 1;
        frame_id_to_write += 1;

        if (i >= 0) {
            break;
        }
    }

    big!("Done writing {}! Clearing buffer", &client.recording_gif_name);
    client.frame_ring_buffer = RingBuffer::new_with_value(60 * 60, None);
    client.recording_gif = false;
}

fn image_data_to_png(raw_data: &[u8], width: u32, height: u32, data: &mut Vec<u8>) {
    //let mut data = Vec::new();

    let mut processed_data: Vec<u8> = Vec::with_capacity(raw_data.len());

    // Hack around upside down data.
    for y in 0..(height as usize) {
        let y = height as usize - y - 1;
        let start = y * width as usize * 4;
        let end = (y + 1) * width as usize * 4;
        processed_data.extend_from_slice(&raw_data[start..end]);
    }

    {
        //let writer = BufWriter::new(&mut data);
        let writer = BufWriter::new(data);
        let mut encoder = png::Encoder::new(writer, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_gamma(png::ScaledFloat::from_scaled(45455)); // 1.0 / 2.2, scaled by 100000
        encoder.set_source_gamma(png::ScaledFloat::new(1.0 / 2.2));     // 1.0 / 2.2, unscaled, but rounded
        let source_chromaticities = png::SourceChromaticities::new(     // Using unscaled instantiation here
            (0.31270, 0.32900),
            (0.64000, 0.33000),
            (0.30000, 0.60000),
            (0.15000, 0.06000)
        );

        encoder.set_source_chromaticities(source_chromaticities);
        let mut writer = encoder.write_header().unwrap();

        writer.write_image_data(&processed_data).unwrap();
    }
}

fn do_add_player(args: &[&str], client: &mut Client) {
    if (args.len() != 0) {
        err!("Expected no arguments to add_player, got {}", args.len());
        return;
    }

    // Nothing drives it: it joins in the next tick and stands still.
    match client.session.player_input_controller.add_player(client.session.game.predicted()) {
        Some(player_id) => {
            info!("Added {:?}", player_id);
        }
        None => {
            err!("Could not add a player, the game is full");
        }
    }
}

fn do_toggle_trailer_mode(args: &[&str], client: &mut Client) {
    if (args.len() != 0) {
        err!("Expected no arguments to trailer_mode, got {}", args.len());
        return;
    }

    client.trailer_mode = !client.trailer_mode;
    if (client.trailer_mode) {
        big!("Enabling trailer mode");
    }
    else {
        big!("Disabling trailer mode");
    }
}

fn do_game_config(args: &[&str], client: &mut Client) {
    if (args.len() != 0) {
        err!("Expected no arguments to game_config, got {}", args.len());
        return;
    }

    println!("{:#?}", client.committed().rules_state.config);
    info!("{:?}", client.committed().rules_state.config);
}

fn do_seed(args: &[&str], client: &mut Client) {
    if (args.len() != 0) {
        err!("Expected no arguments to seed, got {}", args.len());
        return;
    }

    println!("Seed: {}", client.seed);
    info!("Seed: {}", client.seed);
}

fn do_dump_controllers(args: &[&str], _client: &mut Client) {
    if (args.len() != 0) {
        err!("Expected no arguments to dump_controllers, got {}", args.len());
    }

    #[cfg(feature = "steam")]
    {
        if (crate::input::using_steam_input()) {
            info!("Using Steam Input. Listing Connected Controllers:");
            unsafe {
                for i in 0..crate::steam::g_controller_count {
                    let controller_id = crate::steam::g_connected_controllers[i];
                    let input = steamworks::sys::SteamAPI_SteamInput_v006();
                    let input_type = steamworks::sys::SteamAPI_ISteamInput_GetInputTypeForHandle(input, controller_id);
                    info!("Controller Id {} - {:?}", controller_id, input_type);
                }
            }

            return;
        }
    }

    err!("Dump controllers is not implemented for non-steam input");
}