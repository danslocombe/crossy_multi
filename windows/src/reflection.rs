// Water reflections. Ported from Crunda's reflection prepass (core/src/reflection.rs, draw/mod.rs and
// shader/mirror.rs).
//
// Before the main pass the world (background rows, actors, entities; no overlays) is drawn again into a
// target `margin` pixels bigger than the screen on every side, with the camera offset moved by the margin.
// Then, in the main pass after the background and before the entities, a band under the top edge of each
// river shows the scene above the bank mirrored about it (mirror.fs, unchanged from Crunda), so logs, the raft
// and players still draw on top.

use std::mem::MaybeUninit;

use crossy_multi_core::map::{Map, RowType};
use fields_iter::FieldsInspect;

use crate::{c_str_leaky, config_types::ConfigColor};

#[derive(Debug, Default, FieldsInspect)]
pub struct ReflectionConfig {
    pub enabled: bool,
    // Pixels beyond the screen on every side of the prepass, rounded up to a multiple of 16
    // (so the dither pattern lines up between the passes).
    pub margin: i32,

    // The band: how far down from the water's edge (under the bank, under a log) it reaches, and how far above that
    // edge the mirror line sits, so only the upper part of what's above shows reflected (the foot of the bank, the
    // feet of whoever stands on a log, stay hidden behind the edge).
    pub mirror_depth_px: f32,
    pub mirror_inset_px: f32,
    // Opacity at the bank, fading to 0 at the bottom of the band with this power.
    pub mirror_strength: f32,
    pub mirror_fade_power: f32,
    pub mirror_tint: ConfigColor,
    // Sideways wobble: pixels, per pixel of depth, per tick.
    pub mirror_ripple_px: f32,
    pub mirror_ripple_freq: f32,
    pub mirror_ripple_speed: f32,
    // Ordered (Bayer) dither instead of blending.
    pub mirror_dither: bool,
    pub mirror_additive: bool,
}

pub static mut g_reflection_config: MaybeUninit<ReflectionConfig> = MaybeUninit::uninit();

pub fn reflection_config() -> &'static ReflectionConfig {
    unsafe { g_reflection_config.assume_init_ref() }
}

// A multiple of 16 so screen-pinned patterns (Bayer dither) line up between the passes.
pub fn reflection_margin_px(cfg: &ReflectionConfig) -> i32 {
    (cfg.margin.max(0) + 15) / 16 * 16
}

// The river's ripples (water.rs), to bend the band with: the height grid, its top left in screen pixels, its
// size, and pixels of shift per unit of slope.
#[derive(Debug, Clone, Copy)]
pub struct WaterRipples {
    pub texture: raylib_sys::Texture2D,
    pub origin: crossy_multi_core::math::V2,
    pub size: crossy_multi_core::math::V2,
    pub refraction: f32,
}

// A mirror under something floating (a log): what's above top (the log, whoever stands on it) reflected into the
// water below it, from x0 to x1 and depth pixels down (stopping at the river's bottom).
#[derive(Debug, Clone, Copy)]
pub struct MirrorBand {
    pub x0: f32,
    pub x1: f32,
    pub top: f32,
    pub depth: f32,
}

// This frame's prepass.
#[derive(Debug, Clone, Copy)]
pub struct ReflectionScene {
    pub texture: raylib_sys::Texture2D,
    // Only what stands or floats on the water (players on logs, particles over the water), for the mirrors under
    // the logs, so they never reflect the bank. Same size and margin.
    pub floating: raylib_sys::Texture2D,
    // Main pass screen position s is at s + margin in the texture.
    pub margin: f32,
}

pub fn is_water(row_type: &RowType) -> bool {
    match row_type {
        RowType::River(_) | RowType::LobbyRiver => true,
        _ => false,
    }
}

// A river: the rows from top_y down are water. Pixels.
#[derive(Debug, Clone, Copy)]
pub struct WaterBlock {
    pub top: f32,
    pub height: f32,
}

// Rivers on screen (rows screen_y to screen_y + 21, stopping at the bottom of the level like get_row_view;
// asking the map for a row below the bottom generates forever), found from the top edge of each run of water rows.
pub fn water_blocks(map: &Map, round_id: u8, screen_y: i32) -> Vec<WaterBlock> {
    let mut blocks = Vec::new();
    let mut prev_water = is_water(&map.get_row(round_id, screen_y - 1).row_type);
    let mut current: Option<WaterBlock> = None;

    let bottom = (screen_y + 22).min(160 / 8);
    for y in screen_y..bottom {
        let water = is_water(&map.get_row(round_id, y).row_type);
        if water && !prev_water {
            current = Some(WaterBlock { top: y as f32 * 8.0, height: 0.0 });
        }
        if water {
            if let Some(block) = current.as_mut() {
                block.height += 8.0;
            }
        }
        if !water {
            if let Some(block) = current.take() {
                blocks.push(block);
            }
        }
        prev_water = water;
    }

    if let Some(block) = current.take() {
        blocks.push(block);
    }

    blocks
}

pub struct Reflection {
    shader: MirrorShader,
    target: Option<raylib_sys::RenderTexture2D>,
    floating_target: Option<raylib_sys::RenderTexture2D>,
    margin: i32,
}

impl Reflection {
    pub fn load() -> Self {
        Self {
            shader: MirrorShader::load(),
            target: None,
            floating_target: None,
            margin: -1,
        }
    }

    // (Re)creates the prepass target when the margin changes. Call before drawing.
    pub fn prepare(&mut self) {
        let margin = reflection_margin_px(reflection_config());
        if self.target.is_some() && margin == self.margin {
            return;
        }

        unsafe {
            // Queued draws may still read the old targets.
            raylib_sys::rlDrawRenderBatchActive();
            if let Some(old) = self.target.take() {
                raylib_sys::UnloadRenderTexture(old);
            }
            if let Some(old) = self.floating_target.take() {
                raylib_sys::UnloadRenderTexture(old);
            }

            let size = 160 + 2 * margin;
            self.target = Some(raylib_sys::LoadRenderTexture(size, size));
            self.floating_target = Some(raylib_sys::LoadRenderTexture(size, size));
        }
        self.margin = margin;
    }

    // Where the floating prepass goes (ReflectionScene::floating).
    pub fn floating_target(&self) -> Option<raylib_sys::RenderTexture2D> {
        self.floating_target
    }

    pub fn target(&self) -> Option<(raylib_sys::RenderTexture2D, i32)> {
        match self.target {
            Some(target) => Some((target, self.margin)),
            None => None,
        }
    }

    // Draws the mirror band under the top of each river (blocks, from their waterline) from the prepass, and one
    // under each floating log (floating) from the floating prepass. Inside the main pass's BeginMode2D, after the
    // background and before the entities.
    pub fn draw_water(&self, blocks: &[WaterBlock], floating: &[MirrorBand], scene: ReflectionScene, ripples: Option<WaterRipples>, time: f32) {
        self.draw_bands(blocks, &[], scene, ripples, time);
        let floating_scene = ReflectionScene { texture: scene.floating, floating: scene.floating, margin: scene.margin };
        self.draw_bands(&[], floating, floating_scene, ripples, time);
    }

    fn draw_bands(&self, blocks: &[WaterBlock], floating: &[MirrorBand], scene: ReflectionScene, ripples: Option<WaterRipples>, time: f32) {
        let cfg = reflection_config();
        if (blocks.is_empty() && floating.is_empty()) || cfg.mirror_depth_px <= 0.0 {
            return;
        }

        if cfg.mirror_additive {
            unsafe { raylib_sys::BeginBlendMode(raylib_sys::BlendMode::BLEND_ADDITIVE as i32); }
        }

        self.shader.begin(cfg, time, scene, ripples);
        unsafe {
            raylib_sys::rlDisableBackfaceCulling();
            raylib_sys::rlSetTexture(0);
            raylib_sys::rlBegin(raylib_sys::RL_TRIANGLES as i32);

            // Away from the water.
            let normal = (0.0, -1.0);
            let x0 = -(scene.margin);
            let x1 = 160.0 + scene.margin;
            for block in blocks {
                // The band stops at the bottom of the river.
                band(cfg, x0, x1, block.top, block.height, normal);
            }
            for mirror in floating {
                band(cfg, mirror.x0, mirror.x1, mirror.top, mirror.depth, normal);
            }

            raylib_sys::rlEnd();
            raylib_sys::rlDrawRenderBatchActive();
            raylib_sys::rlEnableBackfaceCulling();
            raylib_sys::EndShaderMode();
        }

        if cfg.mirror_additive {
            unsafe { raylib_sys::EndBlendMode(); }
        }
    }
}

// A band from the water's edge top down, from x0 to x1, at most room pixels deep. It mirrors about a line
// mirror_inset_px above top (mirror.fs adds the inset to every depth).
fn band(cfg: &ReflectionConfig, x0: f32, x1: f32, top: f32, room: f32, normal: (f32, f32)) {
    let depth = cfg.mirror_depth_px.min(room);
    if depth <= 0.0 {
        return;
    }
    let outer = top;
    let inner = outer + depth;
    let inner_t = (255.0 * depth / cfg.mirror_depth_px) as u8;

    band_vertex(x0, outer, normal, 0);
    band_vertex(x0, inner, normal, inner_t);
    band_vertex(x1, outer, normal, 0);
    band_vertex(x1, outer, normal, 0);
    band_vertex(x0, inner, normal, inner_t);
    band_vertex(x1, inner, normal, inner_t);
}

// mirror.fs reads the surface normal from the texcoord and the depth fraction from the colour's red channel.
fn band_vertex(x: f32, y: f32, normal: (f32, f32), depth: u8) {
    unsafe {
        raylib_sys::rlColor4ub(depth, 0, 0, 255);
        raylib_sys::rlTexCoord2f(normal.0, normal.1);
        raylib_sys::rlVertex2f(x, y);
    }
}

pub struct MirrorShader {
    shader: raylib_sys::Shader,
    // Crunda's ReflectionUniforms, for sample_reflection.
    scene_loc: i32,
    valid_loc: i32,
    margin_loc: i32,
    screen_size_loc: i32,

    band_depth_loc: i32,
    inset_loc: i32,
    strength_loc: i32,
    fade_power_loc: i32,
    tint_loc: i32,
    ripple_px_loc: i32,
    ripple_freq_loc: i32,
    ripple_speed_loc: i32,
    time_loc: i32,
    dither_loc: i32,
    water_height_loc: i32,
    water_valid_loc: i32,
    water_origin_loc: i32,
    water_size_loc: i32,
    water_refraction_loc: i32,
}

impl MirrorShader {
    pub fn load() -> Self {
        let path = format!("{}/shaders/mirror.fs", crate::resource_dir());
        let shader = unsafe { raylib_sys::LoadShader(std::ptr::null(), c_str_leaky(&path)) };
        if shader.id == unsafe { raylib_sys::rlGetShaderIdDefault() } || shader.locs.is_null() {
            err!("Could not load shader {}", path);
        }

        Self {
            shader,
            scene_loc: location(shader, "reflection_scene"),
            valid_loc: location(shader, "reflection_valid"),
            margin_loc: location(shader, "reflection_margin"),
            screen_size_loc: location(shader, "screen_size"),
            band_depth_loc: location(shader, "band_depth"),
            inset_loc: location(shader, "inset"),
            strength_loc: location(shader, "strength"),
            fade_power_loc: location(shader, "fade_power"),
            tint_loc: location(shader, "tint"),
            ripple_px_loc: location(shader, "ripple_px"),
            ripple_freq_loc: location(shader, "ripple_freq"),
            ripple_speed_loc: location(shader, "ripple_speed"),
            time_loc: location(shader, "time"),
            dither_loc: location(shader, "dither"),
            water_height_loc: location(shader, "water_height"),
            water_valid_loc: location(shader, "water_valid"),
            water_origin_loc: location(shader, "water_origin"),
            water_size_loc: location(shader, "water_size"),
            water_refraction_loc: location(shader, "water_refraction"),
        }
    }

    // Begins the shader; draw the band, then EndShaderMode.
    pub fn begin(&self, cfg: &ReflectionConfig, time: f32, scene: ReflectionScene, ripples: Option<WaterRipples>) {
        unsafe {
            raylib_sys::BeginShaderMode(self.shader);
            // After BeginShaderMode: raylib forgets bound samplers whenever it flushes a batch.
            raylib_sys::SetShaderValueTexture(self.shader, self.scene_loc, scene.texture);
            // Road Toads: the ripples. Something must be bound to the sampler either way.
            let water_texture = match ripples {
                Some(r) => r.texture,
                None => scene.texture,
            };
            raylib_sys::SetShaderValueTexture(self.shader, self.water_height_loc, water_texture);
        }
        match ripples {
            Some(r) => {
                set_int(self.shader, self.water_valid_loc, 1);
                set_vec2(self.shader, self.water_origin_loc, r.origin.x, r.origin.y);
                set_vec2(self.shader, self.water_size_loc, r.size.x, r.size.y);
                set_float(self.shader, self.water_refraction_loc, r.refraction);
            }
            None => {
                set_int(self.shader, self.water_valid_loc, 0);
            }
        }
        set_int(self.shader, self.valid_loc, 1);
        set_float(self.shader, self.margin_loc, scene.margin);
        set_vec2(self.shader, self.screen_size_loc, 160.0, 160.0);

        set_float(self.shader, self.band_depth_loc, cfg.mirror_depth_px);
        set_float(self.shader, self.inset_loc, cfg.mirror_inset_px);
        set_float(self.shader, self.strength_loc, cfg.mirror_strength);
        set_float(self.shader, self.fade_power_loc, cfg.mirror_fade_power);
        let tint = [cfg.mirror_tint.r as f32 / 255.0, cfg.mirror_tint.g as f32 / 255.0, cfg.mirror_tint.b as f32 / 255.0];
        set_vec3(self.shader, self.tint_loc, tint);
        set_float(self.shader, self.ripple_px_loc, cfg.mirror_ripple_px);
        set_float(self.shader, self.ripple_freq_loc, cfg.mirror_ripple_freq);
        set_float(self.shader, self.ripple_speed_loc, cfg.mirror_ripple_speed);
        set_float(self.shader, self.time_loc, time);
        set_int(self.shader, self.dither_loc, if cfg.mirror_dither { 1 } else { 0 });
    }
}

fn location(shader: raylib_sys::Shader, name: &str) -> i32 {
    let loc = unsafe { raylib_sys::GetShaderLocation(shader, c_str_leaky(name)) };
    if loc == -1 {
        err!("Could not find '{}' in the mirror shader", name);
    }
    loc
}

fn set_float(shader: raylib_sys::Shader, loc: i32, value: f32) {
    unsafe {
        raylib_sys::SetShaderValue(shader, loc, (&value as *const f32).cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_FLOAT as i32);
    }
}

fn set_int(shader: raylib_sys::Shader, loc: i32, value: i32) {
    unsafe {
        raylib_sys::SetShaderValue(shader, loc, (&value as *const i32).cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_INT as i32);
    }
}

fn set_vec2(shader: raylib_sys::Shader, loc: i32, x: f32, y: f32) {
    let values = [x, y];
    unsafe {
        raylib_sys::SetShaderValue(shader, loc, values.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC2 as i32);
    }
}

fn set_vec3(shader: raylib_sys::Shader, loc: i32, values: [f32; 3]) {
    unsafe {
        raylib_sys::SetShaderValue(shader, loc, values.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC3 as i32);
    }
}
