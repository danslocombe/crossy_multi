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
mod bigtext;
mod player_local;
mod audio;
mod rope;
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

#[cfg(feature = "steam")]
mod steam;

use std::mem::MaybeUninit;

use fields_iter::FieldsInspect;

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
    if let Some(path) = launch_args.test_file.as_ref() {
        match functional_test::load(path) {
            Ok(script) => test_script = Some(script),
            Err(e) => {
                err!("{}", e);
                std::process::exit(2);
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

    if let Some(path) = launch_args.input_file.as_ref() {
        match scripted_input::load(path) {
            Ok(count) => {
                info!("Loaded {} scripted presses from {}", count, path);
            },
            Err(e) => {
                err!("{}", e);
                std::process::exit(1);
            }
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

        let mut frame_pacing_vsync: Option<bool> = None;
        if testing {
            raylib_sys::SetTargetFPS(0);
        }
        else {
            update_frame_pacing(&mut frame_pacing_vsync);
        }

        // Captures and tests are always windowed and silent so they're consistent and don't disturb anyone.
        let capturing = launch_args.screenshot_frames.is_some() || testing;

        if (settings::get().fullscreen && !capturing) {
            raylib_sys::ToggleBorderlessWindowed();
            raylib_sys::HideCursor();
        }

        raylib_sys::InitAudioDevice();
        if capturing {
            raylib_sys::SetMasterVolume(0.0);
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
            // Before setup, so a panic in setup still writes the JSON.
            functional_test::begin(script, &json_path, launch_args.ticks_per_frame(), state_every);

            functional_test::setup(&mut client, script.start, script.controllers);
            for command in script.commands.iter() {
                console::run_command(command, &mut client);
            }
        }
        if recording {
            functional_test::setup(&mut client, record_start, record_controllers);
            scripted_input::start_recording();
        }

        for command in launch_args.commands.iter() {
            console::run_command(command, &mut client);
        }

        // Recordings must see every tick's real input, so they run one tick per frame.
        let ticks_per_frame = if recording { 1 } else { launch_args.ticks_per_frame() };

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
            for _ in 0..ticks_per_frame {
                tick += 1;
                scripted_input::set_tick(tick);
                client.tick();

                if functional_test::running() {
                    functional_test::after_tick(tick, &client);

                    if functional_test::wants_capture(tick) {
                        raylib_sys::BeginTextureMode(framebuffer);
                        client.draw();
                        raylib_sys::EndTextureMode();
                        let path = functional_test::capture_path(tick);
                        save_framebuffer(&path, &framebuffer);
                        functional_test::add_capture(tick, &path);
                    }

                    if functional_test::finished(tick) {
                        functional_test::write(true, None);
                        client.exit = true;
                        break;
                    }
                }
            }

            if launch_args::real_input() && key_pressed(raylib_sys::KeyboardKey::KEY_GRAVE) {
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
                            client.pause = Some(Pause::new());
                        }
                    }
                }
            }

            if launch_args::real_input() {
                console::tick(&mut client);
            }
            config::tick();

            {
                raylib_sys::BeginTextureMode(framebuffer);
                client.draw();
                raylib_sys::EndTextureMode();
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

                let settings = crate::settings::get();

                //if (settings.crt_shader) {
                {
                    //let iTime_ptr: *const i32 = std::ptr::from_ref(&client.screen_shader.iTime);
                    let iTime_ptr: *const i32 = std::ptr::from_ref(&client.visual_effects.t);
                    raylib_sys::SetShaderValue(client.screen_shader.shader, client.screen_shader.shader_iTime_loc, iTime_ptr.cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_INT as i32);

                    let crt: i32 = if settings.crt {1} else {0};
                    let crt_ptr: *const i32 = std::ptr::from_ref(&crt);
                    raylib_sys::SetShaderValue(client.screen_shader.shader, client.screen_shader.shader_crt_loc, crt_ptr.cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_INT as i32);

                    let vignette: i32 = if settings.vignette {1} else {0};
                    let vignette_ptr: *const i32 = std::ptr::from_ref(&vignette);
                    raylib_sys::SetShaderValue(client.screen_shader.shader, client.screen_shader.shader_vignette_loc, vignette_ptr.cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_INT as i32);

                    let mut amp = client.visual_effects.noise * screen_shader_config().noise_amp_mult;
                    if (!settings.flashing) {
                        amp = 0.0;
                    }
                    let amp_ptr: *const f32 = std::ptr::from_ref(&amp);
                    raylib_sys::SetShaderValue(client.screen_shader.shader, client.screen_shader.shader_amp_loc, amp_ptr.cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_FLOAT as i32);
                    raylib_sys::BeginShaderMode(client.screen_shader.shader);
                }

                raylib_sys::DrawTexturePro(framebuffer.texture, mapping_info.source, mapping_info.destination, raylib_sys::Vector2{ x: 0.0, y: 0.0 }, 0.0, WHITE);

                //if (settings.crt_shader) {
                {
                    raylib_sys::EndShaderMode();
                }

                //if (!client.trailer_mode) {
                    //raylib_sys::DrawFPS(raylib_sys::GetScreenWidth() - 100, 20);
                //}

                /*
                if let Some(editor) = client.game.editor.as_mut() {
                    gui_editor::draw_gui(&mut client.game.local_simulation.simulation, editor);

                    raylib_sys::DrawFPS(raylib_sys::GetScreenWidth() - 100, 20);
                }
                */

                if let Some(pause) = client.pause.as_ref() {
                    pause.draw_gui();
                }

                // Before the console so log lines don't end up in captures.
                if launch_args.should_capture(tick) {
                    capture_frame(&launch_args, tick, &framebuffer);
                }

                console::draw(&client);

                raylib_sys::EndDrawing();
            }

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

// The raw 160x160 game framebuffer, before the screen shader.
unsafe fn save_framebuffer(path: &str, framebuffer: &raylib_sys::RenderTexture2D) { unsafe {
    let mut image = raylib_sys::LoadImageFromTexture(framebuffer.texture);
    // Render textures are stored bottom-up.
    raylib_sys::ImageFlipVertical(&mut image);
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
        let rl_screen_width_f = raylib_sys::GetScreenWidth() as f32;
        let rl_screen_height_f = raylib_sys::GetScreenHeight() as f32;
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

#[derive(Debug, Default, FieldsInspect)]
pub struct ScreenShaderConfig {
    // Screen shader disturbance per unit of VisualEffects::noise.
    pub noise_amp_mult: f32,
}

pub static mut g_screen_shader_config: MaybeUninit<ScreenShaderConfig> = MaybeUninit::uninit();

pub fn screen_shader_config() -> &'static ScreenShaderConfig {
    unsafe { g_screen_shader_config.assume_init_ref() }
}

struct ScreenShader {
    shader: raylib_sys::Shader,
    shader_iTime_loc: i32,
    shader_crt_loc: i32,
    shader_vignette_loc: i32,
    shader_amp_loc: i32,
}

impl ScreenShader {
    pub fn new() -> Self {
        unsafe {
            let path = format!("{}/shaders/pause.fs", resource_dir());
            let shader = raylib_sys::LoadShader(std::ptr::null(), c_str_leaky(&path));
            if shader.id == raylib_sys::rlGetShaderIdDefault() || shader.locs.is_null() {
                err!("Could not load screen shader {}", path);
            }
            let shader_iTime_loc = raylib_sys::GetShaderLocation(shader, c_str_leaky("iTime"));
            let shader_crt_loc = raylib_sys::GetShaderLocation(shader, c_str_leaky("crt"));
            let shader_vignette_loc = raylib_sys::GetShaderLocation(shader, c_str_leaky("vignette"));
            let shader_amp_loc = raylib_sys::GetShaderLocation(shader, c_str_leaky("amp"));
            Self {
                shader,
                shader_iTime_loc,
                shader_crt_loc,
                shader_vignette_loc,
                shader_amp_loc,
            }
        }
    }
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