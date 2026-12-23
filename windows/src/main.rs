#![allow(static_mut_refs)]
#![allow(unused_parens)]
#![allow(non_upper_case_globals)]

// Detaches us from the cmd
#![cfg_attr(feature = "publish", windows_subsystem = "windows")]

#[cfg(feature = "demo")]
pub const DEMO: bool = true;
#[cfg(not(feature = "demo"))]
pub const DEMO: bool = false;

#[cfg(feature = "steam")]
pub const STEAM: bool = true;
#[cfg(not(feature = "steam"))]
pub const STEAM: bool = false;


//#[cfg_attr(not(feature = "publish"), windows_subsystem = "console")]

macro_rules! info {
    ( $( $t:tt )* ) => {
        crate::console::info(&format!( $( $t )* ));
    }
}

macro_rules! big {
    ( $( $t:tt )* ) => {
        crate::console::big(&format!( $( $t )* ));
    }
}

macro_rules! err {
    ( $( $t:tt )* ) => {
        crate::console::err(&format!( $( $t )* ));
    }
}

mod sprites;
mod console;
mod console_lib;
mod entities;
mod client;
mod game;
mod gfx;
mod world;
mod bigtext;
mod player_local;
mod audio;
mod bot_config;
mod antenna;
mod offscreen;
mod wobble_font;
mod rope;
mod grass;
mod wear;
mod ring_buffer;
mod debug_events;
mod draw_analysis;
mod perf_log;
mod snow;
mod road_air;
mod title_screen;
mod raft;
mod settings;
mod pause;
mod input;
mod resource_dir;
mod launch_args;
mod scripted_input;
mod config;
mod config_manager;
mod config_types;
mod file_watcher;
mod functional_test;
mod screen_shader;
mod reflection;
mod scene;
mod bloom;
mod water;
mod net_control;
mod net_game;
mod net_loopback;
mod reactions;
mod hop_drawing;
mod river_life;

#[cfg(feature = "steam")]
mod steam;

use std::mem::MaybeUninit;


use client::Client;
use pause::Pause;
use crossy_multi_core::math::V2;

static mut c_string_temp_allocator: MaybeUninit<CStringAllocator> = MaybeUninit::uninit();
static mut c_string_leaky_allocator: MaybeUninit<CStringAllocator> = MaybeUninit::uninit();

pub fn resource_dir() -> &'static str {
    resource_dir::get()
}

pub fn c_str_temp(s: &str) -> *const i8 {
    unsafe {
        c_string_temp_allocator.assume_init_mut().alloc(s)
    }
}

pub fn c_str_leaky(s: &str) -> *const i8 {
    unsafe {
        c_string_leaky_allocator.assume_init_mut().alloc(s)
    }
}

const screen_width_f: f32 = 160.0;
const screen_height_f: f32 = 160.0;

// The debug events' per-block timings (debug_events.rs), ticked once a frame.
static mut g_analysis: std::mem::MaybeUninit<debug_events::Analysis> = std::mem::MaybeUninit::uninit();

pub fn analysis() -> &'static debug_events::Analysis {
    unsafe { g_analysis.assume_init_ref() }
}

fn main() {
    let args : Vec<_> = std::env::args().collect();
    println!("Parsed args: {:?}", args);
    let launch_args = launch_args::LaunchArgs::parse(&args);
    let debug_param = launch_args.debug;
    if (debug_param) {
        println!("Running in debug mode");
    }

    let testing = launch_args.test_file.is_some();
    let recording = launch_args.record_file.is_some();
    if testing {
        // Isolated and repeatable: only the test's inputs reach the game, the player's files are left alone.
        launch_args::set_real_input(false);
        launch_args::set_user_files(false);
    }
    if testing || recording || launch_args.screenshot_frames.is_some() {
        launch_args::set_deterministic_clock(true);
    }

    // Console first so startup can log.
    console::init_console();
    resource_dir::init();
    config::init_config_watcher();

    let mut test_script = None;
    let mut test_captures = Vec::new();
    if let Some(path) = launch_args.test_file.as_ref() {
        match functional_test::load(path) {
            Ok(script) => test_script = Some(script),
            Err(e) => {
                err!("{}", e);
                std::process::exit(2);
            }
        }
        if let (Some(list), Some(script)) = (launch_args.capture.as_ref(), test_script.as_ref()) {
            match scene::parse_capture_list(list, &script.marks) {
                Ok(specs) => test_captures = specs,
                Err(e) => {
                    err!("--capture: {}", e);
                    std::process::exit(2);
                }
            }
        }
    }

    let mut record_start = functional_test::StartMode::Lobby;
    let mut record_controllers = 2;
    if recording {
        if launch_args.seed.is_none() {
            err!("--record needs --seed");
            std::process::exit(2);
        }
        if let Some(start) = launch_args.start.as_ref() {
            match functional_test::StartMode::parse(start) {
                Some(mode) => record_start = mode,
                None => {
                    err!("--start expects title, lobby or round, got '{}'", start);
                    std::process::exit(2);
                }
            }
        }
        if let Some(n) = launch_args.controllers {
            record_controllers = n as usize;
        }
    }

    if launch_args.screenshot_frames.is_some() {
        if let Err(e) = std::fs::create_dir_all(&launch_args.screenshot_dir) {
            err!("Could not create screenshot dir '{}': {}", launch_args.screenshot_dir, e);
            std::process::exit(1);
        }
    }

    settings::init();

    unsafe {
        c_string_temp_allocator = MaybeUninit::new(CStringAllocator {
            buffers: Vec::new(),
        });
        c_string_leaky_allocator = MaybeUninit::new(CStringAllocator {
            buffers: Vec::new(),
        });

        raylib_sys::SetTraceLogLevel(raylib_sys::TraceLogLevel::LOG_WARNING as i32);
        if testing {
            // Hidden and as fast as it can go.
            raylib_sys::SetConfigFlags(raylib_sys::ConfigFlags::FLAG_WINDOW_HIDDEN as u32);
        }
        else {
            raylib_sys::SetConfigFlags(
                raylib_sys::ConfigFlags::FLAG_WINDOW_RESIZABLE as u32
                | raylib_sys::ConfigFlags::FLAG_VSYNC_HINT as u32);
        }

        raylib_sys::InitWindow(1000, 800, c_str_leaky("Road Toads"));

        // A test scene that starts 'net' plays a networked game against bots in this process (loopback).
        let net_args = match test_script.as_ref() {
            Some(script) if script.start == functional_test::StartMode::Net => launch_args.test_net_args(),
            Some(_) => {
                if launch_args.net.is_some() || launch_args.net_loopback {
                    err!("--net with --test needs a scene that starts 'net'; ignoring it");
                }
                None
            }
            None => launch_args.net_args(),
        };
        // A networked game's windows (not loopback's one) usually share one screen: side by side, sized to fit,
        // never fullscreen.
        let mut net_windows = false;
        if let Some(net) = net_args.as_ref() {
            net_windows = !net.loopback;
        }
        if net_windows {
            let net = net_args.as_ref().unwrap();
            let monitor = raylib_sys::GetCurrentMonitor();
            let monitor_width = raylib_sys::GetMonitorWidth(monitor);
            let monitor_height = raylib_sys::GetMonitorHeight(monitor);
            let slot_width = monitor_width / net.peers.len() as i32;
            let height = ((slot_width - 16) * 4 / 5).min(monitor_height - 120).min(800).max(200);
            let width = height * 5 / 4;
            raylib_sys::SetWindowSize(width, height);
            raylib_sys::SetWindowPosition(slot_width * net.local_peer as i32 + (slot_width - width) / 2, 60);
        }

        let mut frame_pacing_vsync: Option<bool> = None;
        if testing {
            raylib_sys::SetTargetFPS(0);
        }
        else {
            update_frame_pacing(&mut frame_pacing_vsync);
        }

        // Captures and tests are always windowed and silent so they're consistent and don't disturb anyone.
        let capturing = launch_args.screenshot_frames.is_some() || testing;

        if (settings::get().fullscreen && !capturing && !net_windows) {
            raylib_sys::ToggleBorderlessWindowed();
            raylib_sys::HideCursor();
        }

        raylib_sys::InitAudioDevice();
        if capturing {
            raylib_sys::SetMasterVolume(0.0);
        }
        // One set of sound for a networked game's windows on one machine: peer 0's.
        if let Some(net) = net_args.as_ref() {
            if net.local_peer != 0 {
                raylib_sys::SetMasterVolume(0.0);
            }
        }

        raylib_sys::SetExitKey(raylib_sys::KeyboardKey::KEY_NULL as i32);

        crossy_multi_core::set_debug_logger(Box::new(console::QuakeConsoleLogger{}));

        sprites::init_sprites();
        audio::init_audio();

        pause::init_pause_fonts();

        #[cfg(feature = "steam")]
        if !testing {
            steam::init();
        }

        let framebuffer = raylib_sys::LoadRenderTexture(160, 160);

        let mut seed = match launch_args.seed.as_ref() {
            Some(seed) => seed.clone(),
            // Every window of a networked game needs the same map.
            None if net_args.is_some() => "net".to_owned(),
            None => shitty_rand_seed(),
        };
        if let Some(script) = test_script.as_ref() {
            seed = script.seed.clone();
        }
        let mut client = Client::new(debug_param, &seed);

        if let Some(script) = test_script.as_ref() {
            let json_path = match launch_args.json_path.as_ref() {
                Some(path) => path.clone(),
                None => format!("{}.json", script.path),
            };
            let state_every = match launch_args.state_every {
                Some(n) => n,
                None => 1,
            };
            let capture_class = if launch_args.capture_screen { functional_test::CaptureClass::Screen } else { functional_test::CaptureClass::Pixel };
            // Before setup, so a panic in setup still writes the JSON.
            functional_test::begin(script, test_captures.clone(), capture_class, launch_args.capture_region, &json_path, launch_args.ticks_per_frame(), state_every);

            functional_test::setup(&mut client, script.start, script.controllers);
            // Before the scene's commands, so they can change it (net_lag...).
            if let Some(net_args) = net_args.as_ref() {
                client.start_net(net_args);
            }
            for command in script.commands.iter() {
                console::run_command(command, &mut client);
            }
        }
        if recording {
            functional_test::setup(&mut client, record_start, record_controllers);
            scripted_input::start_recording();
        }

        if let Some(net_args) = net_args.as_ref() {
            if client.session.game.net.is_none() && test_script.is_none() {
                client.start_net(net_args);
            }
            let title = if net_args.loopback {
                format!("Road Toads - net peer {} against bots (loopback)", net_args.local_peer)
            }
            else {
                format!("Road Toads - net peer {}", net_args.local_peer)
            };
            if let Ok(title) = std::ffi::CString::new(title) {
                raylib_sys::SetWindowTitle(title.as_ptr());
            }
        }

        for command in launch_args.commands.iter() {
            console::run_command(command, &mut client);
        }

        // Recordings must see every tick's real input, so they run one tick per frame.
        let ticks_per_frame = if recording { 1 } else { launch_args.ticks_per_frame() };

        // Where --screen captures are drawn, made on first use.
        let mut screen_capture_target: Option<raylib_sys::RenderTexture2D> = None;

        g_analysis = std::mem::MaybeUninit::new(debug_events::Analysis::new());
        let init_instant = std::time::Instant::now();
        let mut show_analysis = false;
        // The networked game's status line at the top of the window (F2).
        let mut show_net_status = true;
        let mut perf_log = match launch_args.perf_log.as_ref() {
            Some(path) => perf_log::PerfLog::create(path),
            None => None,
        };

        let mut frame: i64 = 0;
        let mut tick: i64 = 0;
        while !raylib_sys::WindowShouldClose() && !client.exit {
            frame += 1;

            // The window can move to a monitor with a different refresh rate, re-check occasionally.
            if !testing && frame % 60 == 0 {
                update_frame_pacing(&mut frame_pacing_vsync);
            }

            #[cfg(feature = "steam")]
            if !testing {
                // Tick steam input, run callbacks.
                let current_actionset = if client.pause.is_some() || client.title_screen.is_some() {
                    steam::ActionSet::InMenu
                }
                else {
                    steam::ActionSet::InGame
                };
                steam::tick(current_actionset);
            }

            let mapping_info = FrameBufferToScreenInfo::compute(&framebuffer.texture);

            // Drawing doesn't change state, so several ticks can run per drawn frame.
            let tick_block = timed_block!("Tick");
            // Whether the count moved on this frame (captures are of game ticks).
            let mut ticked = false;
            for _ in 0..ticks_per_frame {
                // The count is the game's ticks: while it's paused (the pause menu's open) the client ticks the menu
                // but the count stands still, so scripted presses and recordings line up with the game, not the
                // clock. (A recording saved a pause as idle ticks, and played back the game ran on through them; a
                // scene played in the game lost the presses due while paused.)
                let paused = client.pause.is_some();
                if !paused {
                    tick += 1;
                    ticked = true;
                }
                scripted_input::set_tick(tick);
                client.tick();
                if paused {
                    continue;
                }

                if scene::playing() {
                    scene::after_tick(tick, &mut client);
                }

                if functional_test::running() {
                    functional_test::after_tick(tick, &client);

                    let due = functional_test::captures_due(tick);
                    if !due.is_empty() {
                        draw_game(&mut client, &framebuffer);
                        let region = functional_test::capture_region();
                        for spec in due.iter() {
                            let path = functional_test::capture_path(spec);
                            match functional_test::capture_class() {
                                functional_test::CaptureClass::Pixel => save_framebuffer_region(&path, &framebuffer, region),
                                functional_test::CaptureClass::Screen => save_screen(&path, &client, &framebuffer, &mut screen_capture_target, region),
                            }
                            functional_test::add_capture(spec, tick, &path);
                        }
                    }

                    if functional_test::finished(tick) {
                        functional_test::write(true, None);
                        client.exit = true;
                        break;
                    }
                }
            }
            drop(tick_block);

            // The console is dev only, and not in test runs. It stays usable while a scene plays (for stop).
            let console_allowed = !launch_args::PUBLISH && !functional_test::running();
            if console_allowed && key_pressed(raylib_sys::KeyboardKey::KEY_GRAVE) {
                console::toggle_open();
            };

            if input::toggle_pause() {
                if (console::eating_input()) {
                    console::toggle_open();
                }
                else {
                    if client.pause.is_some() {
                        audio::play("menu_click");
                        client.pause = None;
                    }
                    else {
                        if client.title_screen.is_some() {
                            // Dont allow pausing in title screen
                        }
                        else {
                            audio::play("menu_click");
                            client.pause = Some(Pause::new(client.session.game.net.is_some()));
                        }
                    }
                }
            }

            if console_allowed {
                let _b = timed_block!("Console");
                console::tick(&mut client);
            }
            {
                let _b = timed_block!("Config");
                config::tick();
            }

            {
                let _b = timed_block!("DrawGame");
                draw_game(&mut client, &framebuffer);
            }

            if (client.recording_gif) {
                let image = raylib_sys::LoadImageFromTexture(framebuffer.texture);
                assert_eq!(image.format as i32, raylib_sys::PixelFormat::PIXELFORMAT_UNCOMPRESSED_R8G8B8A8 as i32);
                let data_slice = std::slice::from_raw_parts_mut(image.data.cast(), image.width as usize * image.height as usize * 4);
                client.frame_ring_buffer.push(Some(data_slice.to_vec()));
                raylib_sys::UnloadImage(image);
            }

            {
                raylib_sys::BeginDrawing();
                raylib_sys::ClearBackground(BLACK);

                {
                    let _b = timed_block!("ScreenShader");
                    let (bloom_texture, bloom_blend) = client.gfx.bloom.light();
                    client.gfx.screen_shader.draw_framebuffer(client.ui.visual_effects.t, client.ui.visual_effects.noise, framebuffer.texture, bloom_texture, bloom_blend, &mapping_info);
                }

                //if (!client.trailer_mode) {
                    //raylib_sys::DrawFPS(raylib_sys::GetScreenWidth() - 100, 20);
                //}

                /*
                if let Some(editor) = client.session.game.editor.as_mut() {
                    gui_editor::draw_gui(&mut client.session.game.local_simulation.simulation, editor);

                    raylib_sys::DrawFPS(raylib_sys::GetScreenWidth() - 100, 20);
                }
                */

                if let Some(pause) = client.pause.as_ref() {
                    pause.draw_gui();
                }

                if !launch_args::PUBLISH && key_pressed(raylib_sys::KeyboardKey::KEY_F2) {
                    show_net_status = !show_net_status;
                }
                if !launch_args::PUBLISH && key_pressed(raylib_sys::KeyboardKey::KEY_F3) {
                    if let Some(net) = client.session.game.net.as_mut() {
                        net.next_lag_preset();
                    }
                }
                // In captures (unlike the console's lines): a networked game's screenshots show how it was going.
                if let Some(net) = client.session.game.net.as_ref() {
                    if show_net_status {
                        let line = net.overlay_line();
                        let width = raylib_sys::MeasureText(c_str_temp(&line), 20);
                        raylib_sys::DrawRectangle(4, 4, width + 12, 28, raylib_sys::Color { r: 0, g: 0, b: 0, a: 160 });
                        raylib_sys::DrawText(c_str_temp(&line), 10, 8, 20, WHITE);
                    }
                }

                // Before the console so log lines don't end up in captures.
                if ticked && launch_args.should_capture(tick) {
                    // Text and shapes wait in raylib's batch: draw them before reading the screen back.
                    raylib_sys::rlDrawRenderBatchActive();
                    capture_frame(&launch_args, tick, &framebuffer);
                }

                {
                    let _b = timed_block!("TickDebugAnalysis");
                    g_analysis.assume_init_mut().tick();
                }
                if let Some(log) = perf_log.as_mut() {
                    let counts = [
                        ("cars", client.scene.world.entities.cars.inner.len()),
                        ("logs", client.scene.world.entities.lillipads.inner.len()),
                        ("props", client.scene.world.entities.props.inner.len()),
                        ("corpses", client.scene.world.entities.corpses.inner.len()),
                        ("spectators", client.scene.world.entities.spectators.inner.len()),
                    ];
                    log.write(frame, tick, analysis(), &counts);
                }
                // The debug events overlay, dev only.
                if !launch_args::PUBLISH && key_pressed(raylib_sys::KeyboardKey::KEY_F1) {
                    show_analysis = !show_analysis;
                }
                if show_analysis {
                    let _b = timed_block!("DrawDebugAnalysis");
                    let analysis = g_analysis.assume_init_mut();
                    analysis.tick_ux();
                    draw_analysis::draw_analysis(analysis);
                }

                console::draw(&client);

                let _b = timed_block!("EndDrawing");
                raylib_sys::EndDrawing();
            }

            // After EndDrawing, so the frame's time includes waiting for vsync, like the blocks.
            crate::push!(debug_events::DebugEvent::FrameMarker { seconds_since_init: init_instant.elapsed().as_secs_f32() }, "FrameMarker");
            debug_events::finalize_frame();

            console::flush();

            if launch_args.should_exit(tick) {
                client.exit = true;
            }

            //raylib_sys::UnloadImage(image);
            //raylib_sys::UnloadTexture(texture);

            c_string_temp_allocator.assume_init_mut().clear();
        }

        if let Some(path) = launch_args.record_file.as_ref() {
            functional_test::write_recording(path, &seed, record_start, record_controllers, tick);
        }
    }
}

// Saves the screen (after the screen shader) and optionally the raw 160x160 framebuffer.
unsafe fn capture_frame(launch_args: &launch_args::LaunchArgs, frame: i64, framebuffer: &raylib_sys::RenderTexture2D) { unsafe {
    let path = format!("{}/frame_{:06}.png", launch_args.screenshot_dir, frame);
    let screen_image = raylib_sys::LoadImageFromScreen();
    raylib_sys::ExportImage(screen_image, c_str_temp(&path));
    raylib_sys::UnloadImage(screen_image);
    info!("Saved {}", path);

    if launch_args.screenshot_framebuffer {
        let path = format!("{}/framebuffer_{:06}.png", launch_args.screenshot_dir, frame);
        save_framebuffer(&path, framebuffer);
    }
}}

// The game into the framebuffer: the reflection prepass (when there's water on screen), then the main pass.
unsafe fn draw_game(client: &mut Client, framebuffer: &raylib_sys::RenderTexture2D) { unsafe {
    client.gfx.reflection.prepare();
    let reflection = {
        let _b = timed_block!("ReflectionPrepass");
        client.draw_reflection_prepass()
    };
    client.gfx.bloom.prepare();
    {
        let _b = timed_block!("BloomPrepass");
        client.draw_bloom_prepass();
    }
    {
        let _b = timed_block!("UnderwaterPrepass");
        client.draw_underwater_prepass();
    }
    {
        let _b = timed_block!("HeatPrepass");
        client.draw_heat_prepass();
    }

    raylib_sys::BeginTextureMode(*framebuffer);
    client.draw(reflection);
    raylib_sys::EndTextureMode();

    // The glitch pass: torn bands and the palette scramble, in place, so captures see it too.
    let glitch_params = client.ui.visual_effects.glitch_params();
    if screen_shader::GlitchShader::active(glitch_params) {
        let _b = timed_block!("Glitch");
        client.gfx.glitch.run(client.ui.visual_effects.t, glitch_params, *framebuffer);
    }
}}

// The raw 160x160 game framebuffer, before the screen shader.
unsafe fn save_framebuffer(path: &str, framebuffer: &raylib_sys::RenderTexture2D) { unsafe {
    save_framebuffer_region(path, framebuffer, None);
}}

// The framebuffer, cropped to region (x, y, w, h in framebuffer pixels) if given.
unsafe fn save_framebuffer_region(path: &str, framebuffer: &raylib_sys::RenderTexture2D, region: Option<(i32, i32, i32, i32)>) { unsafe {
    let mut image = raylib_sys::LoadImageFromTexture(framebuffer.texture);
    // Render textures are stored bottom-up.
    raylib_sys::ImageFlipVertical(&mut image);
    if let Some((x, y, w, h)) = region {
        raylib_sys::ImageCrop(&mut image, raylib_sys::Rectangle { x: x as f32, y: y as f32, width: w as f32, height: h as f32 });
    }
    raylib_sys::ExportImage(image, c_str_temp(path));
    raylib_sys::UnloadImage(image);
    info!("Saved {}", path);
}}

// The size --screen captures are drawn at, like the capture window.
const SCREEN_CAPTURE_WIDTH: i32 = 1000;
const SCREEN_CAPTURE_HEIGHT: i32 = 800;

// The framebuffer through the screen shader (as the window shows it, without the pause menu or console),
// drawn offscreen at SCREEN_CAPTURE_WIDTH x SCREEN_CAPTURE_HEIGHT so it doesn't depend on the window.
// region is in framebuffer pixels and maps to where the framebuffer lands.
unsafe fn save_screen(path: &str, client: &Client, framebuffer: &raylib_sys::RenderTexture2D, target: &mut Option<raylib_sys::RenderTexture2D>, region: Option<(i32, i32, i32, i32)>) { unsafe {
    if target.is_none() {
        *target = Some(raylib_sys::LoadRenderTexture(SCREEN_CAPTURE_WIDTH, SCREEN_CAPTURE_HEIGHT));
    }
    let screen = target.unwrap();

    let mapping = FrameBufferToScreenInfo::compute_for_size(&framebuffer.texture, SCREEN_CAPTURE_WIDTH as f32, SCREEN_CAPTURE_HEIGHT as f32);
    raylib_sys::BeginTextureMode(screen);
    raylib_sys::ClearBackground(BLACK);
    let (bloom_texture, bloom_blend) = client.gfx.bloom.light();
    client.gfx.screen_shader.draw_framebuffer(client.ui.visual_effects.t, client.ui.visual_effects.noise, framebuffer.texture, bloom_texture, bloom_blend, &mapping);
    raylib_sys::EndTextureMode();

    let mut image = raylib_sys::LoadImageFromTexture(screen.texture);
    raylib_sys::ImageFlipVertical(&mut image);
    if let Some((x, y, w, h)) = region {
        let scale = mapping.destination.width / screen_width_f;
        raylib_sys::ImageCrop(&mut image, raylib_sys::Rectangle {
            x: mapping.destination.x + x as f32 * scale,
            y: mapping.destination.y + y as f32 * scale,
            width: w as f32 * scale,
            height: h as f32 * scale,
        });
    }
    raylib_sys::ExportImage(image, c_str_temp(path));
    raylib_sys::UnloadImage(image);
    info!("Saved {}", path);
}}

// The game ticks once per frame, so it must run at 60fps.
// On a 60hz monitor pace with vsync (no tearing), otherwise turn vsync off and cap in software.
// Ported from Crunda.
fn update_frame_pacing(pacing_with_vsync: &mut Option<bool>) {
    unsafe {
        let refresh_rate = raylib_sys::GetMonitorRefreshRate(raylib_sys::GetCurrentMonitor());
        let want_vsync = refresh_rate == 60 || refresh_rate == 59;

        if *pacing_with_vsync == Some(want_vsync) {
            return;
        }

        info!(
            "Monitor refresh rate: {}hz -> {}",
            refresh_rate,
            if want_vsync { "vsync pacing" } else { "software 60fps cap (vsync off)" }
        );

        let vsync_flag = raylib_sys::ConfigFlags::FLAG_VSYNC_HINT as u32;
        if want_vsync {
            raylib_sys::SetWindowState(vsync_flag);
            // No software cap; the swap interval paces us.
            raylib_sys::SetTargetFPS(0);
        }
        else {
            raylib_sys::ClearWindowState(vsync_flag);
            raylib_sys::SetTargetFPS(60);
        }

        *pacing_with_vsync = Some(want_vsync);
    }
}

struct CStringAllocator {
    buffers: Vec<(usize, Box<[i8]>)>,
}

impl CStringAllocator {
    pub fn alloc(&mut self, s: &str) -> *const i8 {
        let s_bytes = s.as_bytes();
        for (free_start, buffer) in &mut self.buffers {
            if (*free_start + s_bytes.len() + 1 < buffer.len()) {
                // There is space!
                //println!("Allocated from existing");
                return Self::copy_into_buffer(free_start, buffer, s_bytes);
            }
        }

        // No space, allocate new
        let size = (s_bytes.len() + 1).max(1024);
        let mut new_buf = Vec::new();
        new_buf.resize(size, 0);
        let mut new_buf = new_buf.into_boxed_slice();

        let mut free_start = 0;
        let ret = Self::copy_into_buffer(&mut free_start, &mut new_buf, s_bytes);

        self.buffers.push((free_start, new_buf));
        ret
    }

    fn copy_into_buffer(free_start: &mut usize, buffer: &mut Box<[i8]>, s_bytes: &[u8]) -> *const i8 {
        // @Perf cast and memcpy
        for (i, b) in s_bytes.iter().enumerate() {
            buffer[*free_start + i] = (*b) as i8;
        }

        buffer[*free_start + s_bytes.len()] = 0;

        let ret = unsafe { buffer.as_ptr().byte_add(*free_start) };
        *free_start += s_bytes.len() + 1;

        ret
    }

    pub fn clear(&mut self) {
        for (free_start, _buffer) in &mut self.buffers {
            *free_start = 0;
        }
    }
}

pub struct FrameBufferToScreenInfo {
    mouse_x: i32,
    mouse_y: i32,
    source: raylib_sys::Rectangle,
    destination: raylib_sys::Rectangle,
}

impl FrameBufferToScreenInfo {
    pub unsafe fn compute(framebuffer: &raylib_sys::Texture) -> Self { unsafe {
        let width = raylib_sys::GetScreenWidth() as f32;
        let height = raylib_sys::GetScreenHeight() as f32;
        Self::compute_for_size(framebuffer, width, height)
    }}

    // For a target of this size (the window, or an offscreen capture).
    pub unsafe fn compute_for_size(framebuffer: &raylib_sys::Texture, rl_screen_width_f: f32, rl_screen_height_f: f32) -> Self { unsafe {
        let screen_scale = (rl_screen_width_f / screen_width_f).min(rl_screen_height_f / screen_height_f);

        let source_width = framebuffer.width as f32;

        // This minus is needed to avoid flipping the rendering (for some reason)
        let source_height = -(framebuffer.height as f32);
        //let source_height = (framebuffer.height as f32);

        let destination = raylib_sys::Rectangle{
            x: (rl_screen_width_f - screen_width_f * screen_scale) * 0.5,
            y: (rl_screen_height_f - screen_height_f * screen_scale) * 0.5,
            width: screen_width_f * screen_scale,
            height: screen_height_f * screen_scale,
        };

        // TODO move this out
        // HAcky we put here as we have the remapping maths
        // Makes the mouse pos a frame out but should be fine right?
        let mouse_screen = raylib_sys::GetMousePosition();

        let source = raylib_sys::Rectangle{ x: 0.0, y: 0.0, width: source_width, height: source_height };

        return Self{
            mouse_x: ((mouse_screen.x - destination.x) / screen_scale) as i32,
            mouse_y: ((mouse_screen.y - destination.y) / screen_scale) as i32,
            source: source,
            destination: destination,
        };
    }}
}

fn dan_lerp_v2(p0: V2, p: V2, k: f32) -> V2 {
    V2::new(dan_lerp(p0.x, p.x, k), dan_lerp(p0.y, p.y, k))
}

fn dan_lerp(x0 : f32, x : f32, k : f32) -> f32 {
    (x0 * (k-1.0) + x) / k
}

fn diff(x: f32, y: f32) -> f32 {
    (x - y).abs()
}

fn lerp_snap(x0 : f32, y0 : f32, x1 : f32, y1 : f32) -> raylib_sys::Vector2
{
    let k = 4.0;
    let mut x = dan_lerp(x0, x1, k);
    let mut y = dan_lerp(y0, y1, k);

    let dist = ((x - x1) * (x - x1) + (y - y1) * (y - y1)).sqrt();

    let snap_dir_small = 8.0 * 0.15;
    let snap_dir_large = 8.0 * 3.0;

    if (dist < snap_dir_small || dist > snap_dir_large) {
        x = x1;
        y = y1;
    }

    raylib_sys::Vector2 {
        x : x,
        y : y,
    }
}

fn key_down(k: raylib_sys::KeyboardKey) -> bool {
    unsafe {
        raylib_sys::IsKeyDown(k as i32)
    }
}

fn key_pressed(k: raylib_sys::KeyboardKey) -> bool {
    unsafe {
        raylib_sys::IsKeyPressed(k as i32)
    }
}

fn gamepad_pressed(gamepad_id: i32, button: raylib_sys::GamepadButton) -> bool {
    unsafe {
        raylib_sys::IsGamepadButtonPressed(gamepad_id, button as i32)
    }
}

fn mouse_button_down(mb: raylib_sys::MouseButton) -> bool {
    unsafe {
        raylib_sys::IsMouseButtonDown(mb as i32)
    }
}

fn mouse_button_pressed(mb: raylib_sys::MouseButton) -> bool {
    unsafe {
        raylib_sys::IsMouseButtonPressed(mb as i32)
    }
}

pub const WHITE: raylib_sys::Color = hex_color("fff1e8".as_bytes());
pub const BLACK: raylib_sys::Color = hex_color("000000".as_bytes());

pub const BLUE: raylib_sys::Color = hex_color("1d2b53".as_bytes());
pub const PURPLE: raylib_sys::Color = hex_color("7e2553".as_bytes());
pub const GREEN: raylib_sys::Color = hex_color("00e436".as_bytes());
pub const GREEN_TREE: raylib_sys::Color = hex_color("80ff80".as_bytes());

pub const BROWN: raylib_sys::Color = hex_color("ab5236".as_bytes());
pub const DARKGREY: raylib_sys::Color = hex_color("5f574f".as_bytes());
pub const GREY: raylib_sys::Color = hex_color("c2c3c7".as_bytes());

pub const RED: raylib_sys::Color = hex_color("ff004d".as_bytes());
pub const ORANGE: raylib_sys::Color = hex_color("ffa300".as_bytes());
pub const YELLOW: raylib_sys::Color = hex_color("ffec27".as_bytes());

pub const SEA: raylib_sys::Color = hex_color("29adff".as_bytes());
pub const LILAC: raylib_sys::Color = hex_color("83769c".as_bytes());
pub const PINK: raylib_sys::Color = hex_color("ff77a8".as_bytes());
pub const BEIGE: raylib_sys::Color = hex_color("ffccaa".as_bytes());
pub const BEIGE_TREE: raylib_sys::Color = hex_color("ffeed5".as_bytes());

// The board: each row type's checker colour (the other tile is a lerp of it, but the river's, too close to blend).
pub const GRASS: raylib_sys::Color = hex_color("c4e6b5".as_bytes());
pub const PATH: raylib_sys::Color = hex_color("d1bfdb".as_bytes());
pub const RIVER: raylib_sys::Color = hex_color("6c6ce2".as_bytes());
pub const RIVER_DARK: raylib_sys::Color = hex_color("5b5be7".as_bytes());
pub const ROAD: raylib_sys::Color = hex_color("646469".as_bytes());
pub const ICE: raylib_sys::Color = hex_color("cbdbfc".as_bytes());

// The characters (Skin::color), one per PlayerSkin.
pub const FROG: raylib_sys::Color = hex_color("4aef5c".as_bytes());
pub const BIRD: raylib_sys::Color = hex_color("ff4040".as_bytes());
pub const SNAKE: raylib_sys::Color = hex_color("80ffff".as_bytes());
pub const DUCK: raylib_sys::Color = hex_color("d9a066".as_bytes());
pub const MOUSE: raylib_sys::Color = hex_color("884835".as_bytes());
pub const WOSH: raylib_sys::Color = hex_color("e3abd1".as_bytes());
pub const FROG_ALT: raylib_sys::Color = hex_color("819ecf".as_bytes());
pub const FROG_3: raylib_sys::Color = hex_color("cab56a".as_bytes());
pub const SAUSAGE: raylib_sys::Color = hex_color("734529".as_bytes());

const fn hex_color(s: &[u8]) -> raylib_sys::Color {
    //assert_eq!(s.len(), 6);
    let r = parse_u8_hex([s[0], s[1]]);
    let g = parse_u8_hex([s[2], s[3]]);
    let b = parse_u8_hex([s[4], s[5]]);

    raylib_sys::Color {
        r,
        g,
        b,
        a: 255,
    }
}

const fn parse_u8_hex(s: [u8;2]) -> u8 {
    //assert_eq!(s.len(), 2);
    parse_char_hex(s[0]) * 16 + parse_char_hex(s[1])
}

const fn parse_char_hex(c : u8) -> u8 {
    if (c >= b'0' && c <= b'9') {
        return c - b'0';
    }

    if (c >= b'a' && c <= b'f') {
        return c - b'a' + 10;
    }

    if (c >= b'A' && c <= b'F') {
        return c - b'A' + 10;
    }

    panic!("Unexpected char in hex number")
}

pub fn lerp_color_rgba(c0: raylib_sys::Color, c1: raylib_sys::Color, t: f32) -> raylib_sys::Color {
    let rr = (1.0 - t) * c0.r as f32 + t * c1.r as f32;
    let gg = (1.0 - t) * c0.g as f32 + t * c1.g as f32;
    let bb = (1.0 - t) * c0.b as f32 + t * c1.b as f32;
    let aa = (1.0 - t) * c0.a as f32 + t * c1.a as f32;
    raylib_sys::Color {
        r: rr as u8,
        g: gg as u8,
        b: bb as u8,
        a: aa as u8,
    }
}

pub fn ease_in_quad(x: f32) -> f32 {
    return 1.0 - (1.0 - x) * (1.0 - x);
}

pub fn to_vector2(x: V2) -> raylib_sys::Vector2 {
    raylib_sys::Vector2 { x: x.x, y: x.y }
}

pub fn shitty_rand_seed() -> String {
    // @HACK
    // Generate a random number, should really use rand crate
    // but dont want more depedencies.
    // Allocate something in memory then use the ptr as the seed.

    unsafe {
        let seed = {
            let blah = Box::new(0);
            let ptr = std::ptr::from_ref(&*blah);
            std::mem::transmute::<_, usize>(ptr)
        };
        format!("{}", seed)
    }
}
