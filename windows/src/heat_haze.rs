// Heat haze over roads: last frame's world, displaced, blended over this one (resources/shaders/heat_haze.fs).
//
// After the world is drawn (Client::draw_world) and before the overlays, draw_game copies the framebuffer into the
// history texture (capture), noting where the camera was. Next frame, over each road and fading out above it, the
// haze pass samples that history shifted by the camera's movement since, nudged up a pixel by chance and wobbled
// sideways, at low opacity. The history has last frame's haze in it, so it feeds back: road edges, markings and
// cars leave faint wavering copies that rise and fade.
//
// @Fragile this bends the drawing rules on purpose: the picture depends on the last drawn frame, so drawing a
// frame twice, or at a different tick rate (test runs draw every 16 ticks), gives a different result.

use std::mem::MaybeUninit;

use crossy_multi_core::{map::{Map, RowType}, math::V2};
use fields_iter::FieldsInspect;

use crate::c_str_leaky;

#[derive(Debug, Default, FieldsInspect)]
pub struct HeatHazeConfig {
    pub enabled: bool,
    // Last frame blended over this one at this opacity: how long the trails last (each frame keeps this much).
    pub opacity: f32,
    // Chance per frame that a pixel takes last frame's pixel from one below: the average rise in pixels a frame.
    pub rise: f32,
    // Sideways wobble: pixels, radians per pixel down the screen, radians per tick.
    pub wobble_px: f32,
    pub wobble_freq: f32,
    pub wobble_speed: f32,
    // The haze covers each road and reaches above_px pixels above it, fading out.
    pub above_px: f32,
    // A camera move bigger than this (pixels) since last frame (a cut, a new round) skips the haze for a frame.
    pub max_jump_px: f32,
}

pub static mut g_heat_haze_config: MaybeUninit<HeatHazeConfig> = MaybeUninit::uninit();

pub fn heat_haze_config() -> &'static HeatHazeConfig {
    unsafe { g_heat_haze_config.assume_init_ref() }
}

pub struct HeatHaze {
    shader: raylib_sys::Shader,
    loc_history: i32,
    loc_screen_size: i32,
    loc_camera_delta: i32,
    loc_time: i32,
    loc_rise: i32,
    loc_wobble_px: i32,
    loc_wobble_freq: i32,
    loc_wobble_speed: i32,
    loc_opacity: i32,

    // Last frame's world, and the camera target it was drawn with.
    history: raylib_sys::RenderTexture2D,
    history_camera: V2,
    history_valid: bool,
}

impl HeatHaze {
    pub fn load() -> Self {
        let path = format!("{}/shaders/heat_haze.fs", crate::resource_dir());
        let shader = unsafe { raylib_sys::LoadShader(std::ptr::null(), c_str_leaky(&path)) };
        if shader.id == unsafe { raylib_sys::rlGetShaderIdDefault() } || shader.locs.is_null() {
            err!("Could not load heat haze shader {}", path);
        }
        Self {
            shader,
            loc_history: location(shader, "history"),
            loc_screen_size: location(shader, "screen_size"),
            loc_camera_delta: location(shader, "camera_delta"),
            loc_time: location(shader, "time"),
            loc_rise: location(shader, "rise"),
            loc_wobble_px: location(shader, "wobble_px"),
            loc_wobble_freq: location(shader, "wobble_freq"),
            loc_wobble_speed: location(shader, "wobble_speed"),
            loc_opacity: location(shader, "opacity"),
            history: unsafe { raylib_sys::LoadRenderTexture(160, 160) },
            history_camera: V2::default(),
            history_valid: false,
        }
    }

    // The haze over each road on screen, after the entities. Inside the main pass's BeginMode2D. camera_target is
    // its camera's target.
    pub fn draw(&self, map: &Map, round_id: u8, screen_y: i32, camera_target: V2, time: f32) {
        let cfg = heat_haze_config();
        if !cfg.enabled || !self.history_valid {
            return;
        }
        let delta = camera_target - self.history_camera;
        if delta.mag() > cfg.max_jump_px {
            return;
        }
        let blocks = road_blocks(map, round_id, screen_y);
        if blocks.is_empty() {
            return;
        }

        unsafe {
            raylib_sys::BeginShaderMode(self.shader);
            // After BeginShaderMode: raylib forgets bound samplers whenever it flushes a batch.
            raylib_sys::SetShaderValueTexture(self.shader, self.loc_history, self.history.texture);
        }
        set_vec2(self.shader, self.loc_screen_size, 160.0, 160.0);
        set_vec2(self.shader, self.loc_camera_delta, delta.x, delta.y);
        set_float(self.shader, self.loc_time, time);
        set_float(self.shader, self.loc_rise, cfg.rise.clamp(0.0, 1.0));
        set_float(self.shader, self.loc_wobble_px, cfg.wobble_px);
        set_float(self.shader, self.loc_wobble_freq, cfg.wobble_freq);
        set_float(self.shader, self.loc_wobble_speed, cfg.wobble_speed);
        set_float(self.shader, self.loc_opacity, cfg.opacity.clamp(0.0, 1.0));

        unsafe {
            raylib_sys::rlSetTexture(self.history.texture.id);
            raylib_sys::rlBegin(raylib_sys::RL_QUADS as i32);
            let above = cfg.above_px.max(0.0);
            for &(top, bottom) in blocks.iter() {
                // Fading in from above_px above the road, then over the road itself.
                quad(top - above, top, 0, 255);
                quad(top, bottom, 255, 255);
            }
            raylib_sys::rlEnd();
            raylib_sys::rlSetTexture(0);
            raylib_sys::rlDrawRenderBatchActive();
            raylib_sys::EndShaderMode();
        }
    }

    // Keeps the world just drawn (framebuffer, drawn with the camera at camera_target) for next frame. Between
    // Client::draw_world and draw_overlays, outside any texture mode.
    pub fn capture(&mut self, framebuffer: &raylib_sys::RenderTexture2D, camera_target: V2) {
        if !heat_haze_config().enabled {
            self.history_valid = false;
            return;
        }
        unsafe {
            raylib_sys::BeginTextureMode(self.history);
            raylib_sys::ClearBackground(crate::config_types::TRANSPARENT);
            // Render textures are stored bottom-up; the negative height draws it upright.
            raylib_sys::DrawTextureRec(
                framebuffer.texture,
                raylib_sys::Rectangle { x: 0.0, y: 0.0, width: 160.0, height: -160.0 },
                raylib_sys::Vector2 { x: 0.0, y: 0.0 },
                raylib_sys::Color { r: 255, g: 255, b: 255, a: 255 });
            raylib_sys::EndTextureMode();
        }
        self.history_camera = camera_target;
        self.history_valid = true;
    }
}

// A full-width quad from y0 to y1 (world pixels), with the haze's strength (vertex alpha) a0 at the top and a1 at
// the bottom.
unsafe fn quad(y0: f32, y1: f32, a0: u8, a1: u8) { unsafe {
    let x0 = -64.0;
    let x1 = 224.0;
    raylib_sys::rlColor4ub(255, 255, 255, a0);
    raylib_sys::rlTexCoord2f(0.0, 0.0);
    raylib_sys::rlVertex2f(x0, y0);
    raylib_sys::rlColor4ub(255, 255, 255, a1);
    raylib_sys::rlTexCoord2f(0.0, 1.0);
    raylib_sys::rlVertex2f(x0, y1);
    raylib_sys::rlColor4ub(255, 255, 255, a1);
    raylib_sys::rlTexCoord2f(1.0, 1.0);
    raylib_sys::rlVertex2f(x1, y1);
    raylib_sys::rlColor4ub(255, 255, 255, a0);
    raylib_sys::rlTexCoord2f(1.0, 0.0);
    raylib_sys::rlVertex2f(x1, y0);
}}

// Each run of road rows on screen, as (top, bottom) in world pixels. Stops at the bottom of the level (row 20),
// below which the map must not be asked.
fn road_blocks(map: &Map, round_id: u8, screen_y: i32) -> Vec<(f32, f32)> {
    let mut blocks = Vec::new();
    let mut current: Option<(f32, f32)> = None;
    let bottom = (screen_y + 22).min(20);
    for y in (screen_y - 1)..bottom {
        let road = matches!(map.get_row(round_id, y).row_type, RowType::Road(_));
        if road {
            let top = (y * 8) as f32;
            match current.as_mut() {
                Some(block) => block.1 = top + 8.0,
                None => current = Some((top, top + 8.0)),
            }
        }
        else if let Some(block) = current.take() {
            blocks.push(block);
        }
    }
    if let Some(block) = current.take() {
        blocks.push(block);
    }
    blocks
}

fn location(shader: raylib_sys::Shader, name: &str) -> i32 {
    let loc = unsafe { raylib_sys::GetShaderLocation(shader, c_str_leaky(name)) };
    if loc == -1 {
        err!("Could not find '{}' in the heat haze shader", name);
    }
    loc
}

fn set_float(shader: raylib_sys::Shader, loc: i32, value: f32) {
    unsafe {
        raylib_sys::SetShaderValue(shader, loc, (&value as *const f32).cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_FLOAT as i32);
    }
}

fn set_vec2(shader: raylib_sys::Shader, loc: i32, x: f32, y: f32) {
    let values = [x, y];
    unsafe {
        raylib_sys::SetShaderValue(shader, loc, values.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC2 as i32);
    }
}
