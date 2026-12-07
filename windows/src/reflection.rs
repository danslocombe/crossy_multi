// Water reflections. Ported from Crunda's reflection prepass (core/src/reflection.rs, draw/mod.rs and
// shader/mirror.rs).
//
// Before the main pass the world's sprites (row furniture, grass, actors, entities; no ground or overlays) are
// drawn again into a target `margin` pixels bigger than the screen on every side, with the camera offset moved by
// the margin, each one upside down about its own base (where it meets the ground: begin_mirror / end_mirror round
// its draw), fading out to nothing falloff_px below it (resources/shaders/reflect_prepass.fs), as a slightly rough
// surface blurs a reflection away from where things touch it. That's how a reflection really works in this view: something d pixels back from the water and h tall
// shows only the h - d of it that reaches past the waterline, so a tree further back doesn't reflect its base into
// the middle of the river, and a player on the bank reflects whole. Then in the main pass:
// - a band under the top edge of each river shows the prepass as it is (mirror.fs's Road Toads `premirrored`),
//   shifted down by twice the bank face's height, since the land stands that far above the water;
// - each ice tile shows it unshifted (ice is level with the ground), faint and tinted.
// Logs, the raft and players draw on top.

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

    // Each reflection fades out with distance below where the thing stands, fully transparent falloff_px below.
    pub falloff_px: f32,
    // The band: how far down from the water's edge it reaches.
    pub mirror_depth_px: f32,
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

    // Reflections on ice: over every ice tile at ice_strength, tinted ice_tint. 0 turns them off.
    pub ice_strength: f32,
    pub ice_tint: ConfigColor,
}

// The reflection prepass's shader while it's being drawn (Reflection::begin_prepass to end_prepass), for
// begin_mirror to set each thing's base on. None otherwise.
struct PrepassState {
    shader: raylib_sys::Shader,
    loc_base: i32,
}

static mut g_prepass: Option<PrepassState> = None;

// Where nothing fades: far below anything drawn.
const NO_FADE_BASE: f32 = 1.0e6;

// Sets the base the prepass fades from. Uniforms apply when raylib draws its batch, so the batch drawn so far goes
// first.
fn set_prepass_base(base: f32) {
    unsafe {
        let prepass = &*std::ptr::addr_of!(g_prepass);
        if let Some(state) = prepass {
            raylib_sys::rlDrawRenderBatchActive();
            set_float(state.shader, state.loc_base, base);
        }
    }
}

// Draws what follows upside down about the world line y = base (fading out below it in the prepass), until
// end_mirror: for the reflection prepass, round each thing standing on the ground at base. A transform, so the
// draws inside don't need to know.
pub fn begin_mirror(base: f32) {
    set_prepass_base(base);
    unsafe {
        raylib_sys::rlPushMatrix();
        // y -> 2 * base - y, as one matrix (column major) so there's no question of which way chained calls apply.
        let m: [f32; 16] = [
            1.0, 0.0, 0.0, 0.0,
            0.0, -1.0, 0.0, 0.0,
            0.0, 0.0, 1.0, 0.0,
            0.0, 2.0 * base, 0.0, 1.0,
        ];
        raylib_sys::rlMultMatrixf(m.as_ptr());
    }
}

pub fn end_mirror() {
    unsafe {
        raylib_sys::rlPopMatrix();
    }
    set_prepass_base(NO_FADE_BASE);
}

// How a reflection is drawn over a surface: its strength and tint, how far down from the surface's edge it fades
// out over (and with what power), its sideways wobble, and how far down it's shifted (twice the surface's height
// below the ground).
struct ReflectionLook {
    depth: f32,
    strength: f32,
    fade_power: f32,
    tint: raylib_sys::Color,
    ripple_px: f32,
    shift: f32,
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

// This frame's prepass.
#[derive(Debug, Clone, Copy)]
pub struct ReflectionScene {
    pub texture: raylib_sys::Texture2D,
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
    prepass_shader: raylib_sys::Shader,
    prepass_loc_target_height: i32,
    prepass_loc_margin: i32,
    prepass_loc_camera_y: i32,
    prepass_loc_base: i32,
    prepass_loc_falloff: i32,
    target: Option<raylib_sys::RenderTexture2D>,
    margin: i32,
}

impl Reflection {
    pub fn load() -> Self {
        let path = format!("{}/shaders/reflect_prepass.fs", crate::resource_dir());
        let prepass_shader = unsafe { raylib_sys::LoadShader(std::ptr::null(), c_str_leaky(&path)) };
        if prepass_shader.id == unsafe { raylib_sys::rlGetShaderIdDefault() } || prepass_shader.locs.is_null() {
            err!("Could not load shader {}", path);
        }
        Self {
            shader: MirrorShader::load(),
            prepass_shader,
            prepass_loc_target_height: location(prepass_shader, "target_height"),
            prepass_loc_margin: location(prepass_shader, "margin"),
            prepass_loc_camera_y: location(prepass_shader, "camera_y"),
            prepass_loc_base: location(prepass_shader, "base"),
            prepass_loc_falloff: location(prepass_shader, "falloff"),
            target: None,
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
            // Queued draws may still read the old target.
            raylib_sys::rlDrawRenderBatchActive();
            if let Some(old) = self.target.take() {
                raylib_sys::UnloadRenderTexture(old);
            }

            let size = 160 + 2 * margin;
            self.target = Some(raylib_sys::LoadRenderTexture(size, size));
        }
        self.margin = margin;
    }

    // Starts drawing the prepass's sprites, after its BeginMode2D (camera_y is that camera's target y): the fading
    // shader, and a blend that keeps the target's alpha right where faded sprites overlap (stored colour is
    // premultiplied; mirror.fs undoes it). Draw, mirroring with begin_mirror / end_mirror, then end_prepass.
    pub fn begin_prepass(&self, camera_y: f32) {
        let cfg = reflection_config();
        let target_height = (160 + 2 * self.margin) as f32;
        unsafe {
            raylib_sys::rlDrawRenderBatchActive();
            // RGB: src alpha, 1 - src alpha. Alpha: 1, 1 - src alpha. Both add.
            raylib_sys::rlSetBlendFactorsSeparate(0x0302, 0x0303, 1, 0x0303, 0x8006, 0x8006);
            raylib_sys::BeginBlendMode(raylib_sys::BlendMode::BLEND_CUSTOM_SEPARATE as i32);
            raylib_sys::BeginShaderMode(self.prepass_shader);
        }
        set_float(self.prepass_shader, self.prepass_loc_target_height, target_height);
        set_float(self.prepass_shader, self.prepass_loc_margin, self.margin as f32);
        set_float(self.prepass_shader, self.prepass_loc_camera_y, camera_y);
        set_float(self.prepass_shader, self.prepass_loc_falloff, cfg.falloff_px);
        set_float(self.prepass_shader, self.prepass_loc_base, NO_FADE_BASE);
        unsafe {
            g_prepass = Some(PrepassState { shader: self.prepass_shader, loc_base: self.prepass_loc_base });
        }
    }

    pub fn end_prepass(&self) {
        unsafe {
            raylib_sys::rlDrawRenderBatchActive();
            g_prepass = None;
            raylib_sys::EndShaderMode();
            raylib_sys::EndBlendMode();
        }
    }

    pub fn target(&self) -> Option<(raylib_sys::RenderTexture2D, i32)> {
        match self.target {
            Some(target) => Some((target, self.margin)),
            None => None,
        }
    }

    // Draws the reflection band under the top of each river (blocks, from their waterline): the prepass shifted down
    // by twice wall_px (the land's height above the water). Inside the main pass's BeginMode2D, after the
    // background and before the entities.
    pub fn draw_water(&self, blocks: &[WaterBlock], wall_px: f32, scene: ReflectionScene, ripples: Option<WaterRipples>, time: f32) {
        let cfg = reflection_config();
        if blocks.is_empty() || cfg.mirror_depth_px <= 0.0 {
            return;
        }
        let look = ReflectionLook {
            depth: cfg.mirror_depth_px,
            strength: cfg.mirror_strength,
            fade_power: cfg.mirror_fade_power,
            tint: *cfg.mirror_tint,
            ripple_px: cfg.mirror_ripple_px,
            shift: 2.0 * wall_px,
        };

        if cfg.mirror_additive {
            unsafe { raylib_sys::BeginBlendMode(raylib_sys::BlendMode::BLEND_ADDITIVE as i32); }
        }

        self.shader.begin(cfg, &look, time, scene, ripples);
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
                band(look.depth, x0, x1, block.top, block.height, normal);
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

    // Draws the reflections on each ice tile (tiles, as (x, row)): the prepass as it is, faint, tinted, no wobble.
    // Inside the main pass's BeginMode2D, after the ground and before the entities.
    pub fn draw_ice(&self, tiles: &[(i32, i32)], scene: ReflectionScene, time: f32) {
        let cfg = reflection_config();
        if tiles.is_empty() || cfg.ice_strength <= 0.0 {
            return;
        }
        let look = ReflectionLook {
            depth: 8.0,
            strength: cfg.ice_strength,
            fade_power: 1.0,
            tint: *cfg.ice_tint,
            ripple_px: 0.0,
            shift: 0.0,
        };

        self.shader.begin(cfg, &look, time, scene, None);
        unsafe {
            raylib_sys::rlDisableBackfaceCulling();
            raylib_sys::rlSetTexture(0);
            raylib_sys::rlBegin(raylib_sys::RL_TRIANGLES as i32);
            let normal = (0.0, -1.0);
            for &(x, row) in tiles.iter() {
                let x0 = (x * 8) as f32;
                let y0 = (row * 8) as f32;
                // No fade: the whole tile at full strength (depth fraction 0).
                band_vertex(x0, y0, normal, 0);
                band_vertex(x0, y0 + 8.0, normal, 0);
                band_vertex(x0 + 8.0, y0, normal, 0);
                band_vertex(x0 + 8.0, y0, normal, 0);
                band_vertex(x0, y0 + 8.0, normal, 0);
                band_vertex(x0 + 8.0, y0 + 8.0, normal, 0);
            }
            raylib_sys::rlEnd();
            raylib_sys::rlDrawRenderBatchActive();
            raylib_sys::rlEnableBackfaceCulling();
            raylib_sys::EndShaderMode();
        }
    }
}

// A band from the water's edge top down, from x0 to x1, at most room pixels deep, fading out over full_depth.
fn band(full_depth: f32, x0: f32, x1: f32, top: f32, room: f32, normal: (f32, f32)) {
    let depth = full_depth.min(room);
    if depth <= 0.0 {
        return;
    }
    let outer = top;
    let inner = outer + depth;
    let inner_t = (255.0 * depth / full_depth) as u8;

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
    premirrored_loc: i32,
    premirror_shift_loc: i32,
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
            premirrored_loc: location(shader, "premirrored"),
            premirror_shift_loc: location(shader, "premirror_shift"),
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
    fn begin(&self, cfg: &ReflectionConfig, look: &ReflectionLook, time: f32, scene: ReflectionScene, ripples: Option<WaterRipples>) {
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

        set_float(self.shader, self.band_depth_loc, look.depth);
        set_float(self.shader, self.inset_loc, 0.0);
        set_int(self.shader, self.premirrored_loc, 1);
        set_float(self.shader, self.premirror_shift_loc, look.shift);
        set_float(self.shader, self.strength_loc, look.strength);
        set_float(self.shader, self.fade_power_loc, look.fade_power);
        let tint = [look.tint.r as f32 / 255.0, look.tint.g as f32 / 255.0, look.tint.b as f32 / 255.0];
        set_vec3(self.shader, self.tint_loc, tint);
        set_float(self.shader, self.ripple_px_loc, look.ripple_px);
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
