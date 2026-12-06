use std::{io::BufWriter, mem::MaybeUninit, str::FromStr};

use crossy_multi_core::{crossy_ruleset::{CrossyRulesetFST, EndWinnerState, WINNER_TIME_US}, ring_buffer::RingBuffer, timeline::{Timeline, TICK_INTERVAL_US}, DebugLogger, Input, PlayerId, PlayerInputs, Pos};

use crate::{console_lib::{AutocompleteHandler, Command, CommandSet, Console, LineType}, player_local::{PlayerInputController, Skin}, Client};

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

#[cfg(test)]
mod tests;

static mut g_console: MaybeUninit<Console<Client>> = MaybeUninit::uninit();
static mut g_console_initialized: bool = false;

pub fn init_console() {
    let commands = vec![
        Command::new("help", Box::new(do_help)),
        Command::new("new", Box::new(do_new)),
        Command::new("exit", Box::new(do_exit)),
        Command::new("debug", Box::new(do_toggle_debug)),
        Command::new("skin", Box::new(do_set_skin)),
        Command::new("win", Box::new(do_win)),
        Command::new("min_players", Box::new(do_set_min_players)),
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
        Command::new("goto", Box::new(do_goto)),
        Command::new("get", Box::new(do_get)),
        Command::new("set", Box::new(do_set)),
        Command::new("clear", Box::new(do_clear)),
        Command::new("panic", Box::new(do_panic)),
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
                lambda: autocomplete_goto,
            },
        ],
    };

    // Test runs leave the console history and log alone (output still goes to stdout).
    let mut console = if crate::launch_args::user_files() {
        let storage_root = crate::settings::storage_root();
        _ = std::fs::create_dir_all(&storage_root);

        let mut console = Console::new_with_file(command_set, format!("{}/console.history", storage_root));
        console.output_log_file = Some(format!("{}/log.txt", storage_root));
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

fn autocomplete_skin(args: &[&str]) -> Vec<String> {
    let Some(last) = args.last() else {
        return Vec::new();
    };

    let mut completions = Vec::new();
    for skin in crate::player_local::g_all_skins {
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
    let mut config = client.timeline.top_state().rules_state.config.clone();
    config.bypass_lobby = true;
    client.timeline = Timeline::from_seed(config, &seed);
    client.seed = seed;

    client.player_input_controller = PlayerInputController::default();
    client.entities.clear_round_entities();
    client.entities.players.inner.clear();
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

    let mut player_id = PlayerId(1);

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
    if let Ok(s) = crate::player_local::PlayerSkin::from_str(args.last().unwrap()) {
        skin = Skin::from_enum(s);
    }
    else {
        err!("Could not parse {} as a Skin", args.last().unwrap());
        return;
    }

    if let Some(player) = client.entities.players.inner.iter_mut().find(|x| x.player_id == player_id) {
        player.skin = skin;
    }
    else {
        err!("Could not find player with PlayerId {}", player_id.0);
    }
}

fn do_win(args: &[&str], client: &mut Client) {
    if (args.len() > 1) {
        err!("Expected zero or one arguments to 'win' got {}", args.len());
        return;
    }

    let mut player_id = PlayerId(1);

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
        remaining_us: WINNER_TIME_US,
    });

    client.timeline.states.front_mut().unwrap().rules_state.fst = state;
}

fn do_set_min_players(args: &[&str], client: &mut Client) {
    if (args.len() != 1) {
        err!("Expected one arguments to 'min_players' got {}", args.len());
        return;
    }

    if let Ok(min_count) = args[0].parse() {
        info!("Setting min_count to {}", min_count);
        client.timeline.top_state_mut_unsafe().rules_state.config.minimum_players = min_count;
    }
    else {
        err!("Could not parse {} as a number", args[0]);
    }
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
    client.title_screen = None;
    client.pause = None;

    if !matches!(client.timeline.top_state().rules_state.fst, CrossyRulesetFST::Lobby { .. }) {
        err!("start_round only works from the lobby, use 'lobby' first");
        return;
    }

    for device in crate::input::JOIN_ORDER {
        if client.timeline.top_state().player_states.count_populated() >= player_count {
            break;
        }

        client.player_input_controller.join(device, &mut client.timeline, &mut client.entities.players, &client.entities.outfit_switchers);
    }

    let joined = client.timeline.top_state().player_states.count_populated();
    let config = &mut client.timeline.top_state_mut_unsafe().rules_state.config;
    let prev_bypass_lobby = config.bypass_lobby;
    config.bypass_lobby = true;
    if (config.minimum_players as usize > joined) {
        info!("Lowering min_players from {} to {}", config.minimum_players, joined);
        config.minimum_players = joined as u8;
    }

    // Raft departure plus the intro countdown is ~600 ticks.
    let mut ticks = 0;
    while !matches!(client.timeline.top_state().rules_state.fst, CrossyRulesetFST::Round(_)) {
        if ticks > 5000 {
            err!("start_round: round did not start after {} ticks", ticks);
            break;
        }

        client.timeline.tick(Some(PlayerInputs::default()), TICK_INTERVAL_US);
        ticks += 1;
    }

    client.timeline.top_state_mut_unsafe().rules_state.config.bypass_lobby = prev_bypass_lobby;
    info!("start_round: {} players, round started after {} ticks", joined, ticks);
}

// A place `goto` can take you: a seed whose round 1 starts with it, going up from the start line.
pub struct GotoPlace {
    pub name: &'static str,
    pub seed: &'static str,
    pub about: &'static str,
}

// Checked by console/tests.rs. A map generation change can move what a seed starts with; pick a new one by looking
// at round 1's rows (`python windows/tests/functional/rt.py` on a 1-tick `start round` file shows them).
pub const GOTO_PLACES: [GotoPlace; 4] = [
    GotoPlace { name: "water", seed: "rt10", about: "a river straight above the start line" },
    GotoPlace { name: "rivers", seed: "r8", about: "two rivers full of logs on the first screen" },
    GotoPlace { name: "road", seed: "r2", about: "a road straight above the start line" },
    GotoPlace { name: "ice", seed: "r3", about: "ice just above the start line" },
];

// goto <place> [players]: restarts on the place's seed and starts round 1, skipping the title, lobby and countdown.
fn do_goto(args: &[&str], client: &mut Client) {
    if args.is_empty() || args.len() > 2 {
        info("Usage: goto <place> [player_count]");
        for place in GOTO_PLACES.iter() {
            info!("  {} ({}): {}", place.name, place.seed, place.about);
        }
        return;
    }

    let mut found = None;
    for place in GOTO_PLACES.iter() {
        if place.name.eq_ignore_ascii_case(args[0]) {
            found = Some(place);
        }
    }
    let Some(place) = found else {
        err!("No goto place '{}'; 'goto' lists them", args[0]);
        return;
    };

    let mut player_count = 2;
    if args.len() == 2 {
        match parse_player_count(args[1]) {
            Some(count) => player_count = count,
            None => return,
        }
    }

    big!("Goto {}: seed '{}'", place.name, place.seed);
    client.title_screen = None;
    client.goto_loby_seed(place.seed, Some(false));
    start_round(client, player_count);
}

fn autocomplete_goto(args: &[&str]) -> Vec<String> {
    let Some(last) = args.last() else {
        return Vec::new();
    };

    let mut completions = Vec::new();
    for place in GOTO_PLACES.iter() {
        if place.name.contains(&last.to_lowercase()) {
            completions.push(place.name.to_owned());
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

    //data
}

fn do_add_player(args: &[&str], client: &mut Client) {
    if (args.len() != 0) {
        err!("Expected no arguments to add_player, got {}", args.len());
        return;
    }

    let mut registration = None;
    let mut dummy_player_inputs = PlayerInputs::default();
    let mut new_players = Vec::new();
    PlayerInputController::create_player(
        &mut registration,
        Input::None,
        &mut dummy_player_inputs,
        &mut client.timeline,
        &mut client.entities.players,
        &client.entities.outfit_switchers,
        &mut new_players,
        None,
        None);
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

    println!("{:#?}", client.timeline.top_state().rules_state.config);
    info!("{:?}", client.timeline.top_state().rules_state.config);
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