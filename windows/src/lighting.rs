// Scene lighting, two layers, both drawn before the main pass (Client::draw_lighting_prepass):
//
// - Darkness: away from the players the scene is shaded towards darkness_tint. The shade target (framebuffer
//   sized) is cleared to the tint and each player adds a soft circle of light; Client::draw multiplies it over
//   the world in the framebuffer, before the overlays (text, countdown), so it stays pixel-crisp and captures and
//   gif recordings include it. `darkness` eases in while players are on screen.
//
// - Bloom, ported from Crunda (client/src/framebuffer_shader.rs, BloomLightBlurShader): things that glow (crowns,
//   car headlights, a glow round players) draw light into the light target, bloom_scale times the framebuffer's
//   size; it's blurred with bloom_lightblur.fs (horizontal into blur_tmp, vertical back into light, so no pass
//   reads the target it writes) and composite.fs adds it over the screen. Not in framebuffer captures.
//
// Visual only: nothing here feeds back into the game.

use std::mem::MaybeUninit;

use crossy_multi_core::math::V2;
use fields_iter::FieldsInspect;

use crate::{c_str_leaky, config_types::ConfigColor};

#[derive(Debug, Default, FieldsInspect)]
pub struct LightingConfig {
    pub darkness_enabled: bool,
    // The shade away from any light, multiplied over the scene.
    pub darkness_tint: ConfigColor,
    // Fraction of the way to fully dark (or back) per tick.
    pub darkness_fade: f32,
    // Each player's light: full inside radius, fading to nothing over falloff more, in pixels, round the centre
    // of the player's tile.
    pub player_light_radius: f32,
    pub player_light_falloff: f32,
    // 0 fades smoothly; n steps the falloff into n rings (pixel art style).
    pub player_light_bands: i32,

    pub bloom_enabled: bool,
    // How much of the blurred light composite.fs adds.
    pub bloom_blend: f32,
    // Light target size per framebuffer pixel: 1 blurs in game pixels (chunky), 4 is smooth.
    pub bloom_scale: i32,
    // Blur: kernel_size taps each side (max 8), blur_step game pixels apart.
    pub bloom_blur_step: f32,
    pub bloom_kernel_size: i32,

    // Emitters. Opacity 0 turns one off.
    pub player_glow_opacity: f32,
    pub crown_glow_opacity: f32,
    pub headlight_color: ConfigColor,
    pub headlight_radius: f32,
}

pub static mut g_lighting_config: MaybeUninit<LightingConfig> = MaybeUninit::uninit();

pub fn lighting_config() -> &'static LightingConfig {
    unsafe { g_lighting_config.assume_init_ref() }
}

pub struct Lighting {
    blur_shader: BlurShader,
    shade: Option<raylib_sys::RenderTexture2D>,
    light: Option<raylib_sys::RenderTexture2D>,
    blur_tmp: Option<raylib_sys::RenderTexture2D>,
    scale: i32,

    // 0 to 1, how dark the scene is away from players. Eased in tick.
    pub darkness: f32,
}

impl Lighting {
    pub fn load() -> Self {
        Self {
            blur_shader: BlurShader::load(),
            shade: None,
            light: None,
            blur_tmp: None,
            scale: 0,
            darkness: 0.0,
        }
    }

    // Once per tick, after the entities: ease the darkness in while players are on screen, out otherwise.
    pub fn tick(&mut self, players_on_screen: bool) {
        let cfg = lighting_config();
        let target = if cfg.darkness_enabled && players_on_screen { 1.0 } else { 0.0 };
        let fade = cfg.darkness_fade.clamp(0.0, 1.0);
        self.darkness += (target - self.darkness) * fade;
        if (target - self.darkness).abs() < 0.001 {
            self.darkness = target;
        }
    }

    // (Re)creates the targets when the bloom scale changes. Call before drawing.
    pub fn prepare(&mut self) {
        let scale = lighting_config().bloom_scale.clamp(1, 8);
        if self.shade.is_some() && scale == self.scale {
            return;
        }

        unsafe {
            // Queued draws may still read the old targets.
            raylib_sys::rlDrawRenderBatchActive();
            if self.shade.is_none() {
                self.shade = Some(raylib_sys::LoadRenderTexture(160, 160));
            }
            if let Some(old) = self.light.take() {
                raylib_sys::UnloadRenderTexture(old);
            }
            if let Some(old) = self.blur_tmp.take() {
                raylib_sys::UnloadRenderTexture(old);
            }

            let size = 160 * scale;
            let light = raylib_sys::LoadRenderTexture(size, size);
            let blur_tmp = raylib_sys::LoadRenderTexture(size, size);
            let bilinear = raylib_sys::TextureFilter::TEXTURE_FILTER_BILINEAR as i32;
            raylib_sys::SetTextureFilter(light.texture, bilinear);
            raylib_sys::SetTextureFilter(blur_tmp.texture, bilinear);
            self.light = Some(light);
            self.blur_tmp = Some(blur_tmp);
        }
        self.scale = scale;
    }

    pub fn shade_target(&self) -> raylib_sys::RenderTexture2D {
        self.shade.expect("Lighting::prepare first")
    }

    pub fn light_target(&self) -> raylib_sys::RenderTexture2D {
        self.light.expect("Lighting::prepare first")
    }

    pub fn scale(&self) -> i32 {
        self.scale
    }

    // The blurred light for composite.fs, and how much of it to add.
    pub fn bloom(&self) -> (raylib_sys::Texture2D, f32) {
        let cfg = lighting_config();
        let blend = if cfg.bloom_enabled { cfg.bloom_blend.max(0.0) } else { 0.0 };
        (self.light_target().texture, blend)
    }

    // The shade's clear colour: white (no shading) to darkness_tint as darkness goes 0 to 1.
    pub fn shade_clear_color(&self) -> raylib_sys::Color {
        crate::lerp_color_rgba(crate::WHITE, *lighting_config().darkness_tint, self.darkness)
    }

    // A player's light into the bound shade target, additively. center in pixels.
    pub fn draw_player_light(center: V2) {
        let cfg = lighting_config();
        let white = crate::WHITE;
        let clear = raylib_sys::Color { r: 255, g: 255, b: 255, a: 0 };
        let radius = cfg.player_light_radius.max(0.0);
        let falloff = cfg.player_light_falloff.max(0.0);
        unsafe {
            raylib_sys::DrawCircleV(crate::to_vector2(center), radius, white);

            if cfg.player_light_bands <= 0 {
                raylib_sys::DrawCircleGradient(center.x as i32, center.y as i32, radius + falloff, white, clear);
                return;
            }

            // Rings, each adding an equal share, so the light steps down from full at radius to none at the edge.
            let bands = cfg.player_light_bands;
            let share = raylib_sys::Color { r: 255, g: 255, b: 255, a: (255 / (bands + 1)) as u8 };
            for i in 1..=bands {
                let r = radius + falloff * i as f32 / bands as f32;
                raylib_sys::DrawCircleV(crate::to_vector2(center), r, share);
            }
        }
    }

    // Blurs the light target in place, horizontally into blur_tmp then vertically back.
    pub fn blur(&self) {
        let cfg = lighting_config();
        let light = self.light_target();
        let tmp = self.blur_tmp.expect("Lighting::prepare first");
        let step = cfg.bloom_blur_step.max(0.0) * self.scale as f32;
        let kernel = cfg.bloom_kernel_size.clamp(0, 8);

        self.blur_shader.pass(light, tmp, V2::new(1.0, 0.0), step, kernel);
        self.blur_shader.pass(tmp, light, V2::new(0.0, 1.0), step, kernel);
    }

    // Multiplies the shade over the bound framebuffer. Outside BeginMode2D.
    pub fn draw_darkness(&self) {
        if self.darkness <= 0.0 {
            return;
        }

        let shade = self.shade_target();
        unsafe {
            raylib_sys::BeginBlendMode(raylib_sys::BlendMode::BLEND_MULTIPLIED as i32);
            draw_target(shade, 160.0);
            raylib_sys::EndBlendMode();
        }
    }
}

// A render target's texture drawn upright at (0, 0), size x size. Render textures are stored bottom-up.
fn draw_target(target: raylib_sys::RenderTexture2D, size: f32) {
    let w = target.texture.width as f32;
    let h = target.texture.height as f32;
    unsafe {
        raylib_sys::DrawTexturePro(
            target.texture,
            raylib_sys::Rectangle { x: 0.0, y: 0.0, width: w, height: -h },
            raylib_sys::Rectangle { x: 0.0, y: 0.0, width: size, height: size },
            raylib_sys::Vector2 { x: 0.0, y: 0.0 },
            0.0,
            crate::WHITE);
    }
}

struct BlurShader {
    shader: raylib_sys::Shader,
    loc_blur_direction: i32,
    loc_blur_radius: i32,
    loc_kernel_size: i32,
}

impl BlurShader {
    fn load() -> Self {
        let path = format!("{}/shaders/bloom_lightblur.fs", crate::resource_dir());
        let shader = unsafe { raylib_sys::LoadShader(std::ptr::null(), c_str_leaky(&path)) };
        if shader.id == unsafe { raylib_sys::rlGetShaderIdDefault() } || shader.locs.is_null() {
            err!("Could not load bloom blur shader {}", path);
        }

        Self {
            shader,
            loc_blur_direction: location(shader, "blurDirection"),
            loc_blur_radius: location(shader, "blurRadius"),
            loc_kernel_size: location(shader, "kernelSize"),
        }
    }

    // One blur pass from source into dest (replacing it).
    fn pass(&self, source: raylib_sys::RenderTexture2D, dest: raylib_sys::RenderTexture2D, direction: V2, radius: f32, kernel_size: i32) {
        unsafe {
            raylib_sys::BeginTextureMode(dest);
            raylib_sys::ClearBackground(crate::config_types::TRANSPARENT);
            // Replace, don't blend: the blurred light is the output.
            raylib_sys::rlSetBlendFactors(1, 0, 0x8006);
            raylib_sys::BeginBlendMode(raylib_sys::BlendMode::BLEND_CUSTOM as i32);

            let dir = [direction.x, direction.y];
            raylib_sys::SetShaderValue(self.shader, self.loc_blur_direction, dir.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC2 as i32);
            raylib_sys::SetShaderValue(self.shader, self.loc_blur_radius, (&radius as *const f32).cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_FLOAT as i32);
            raylib_sys::SetShaderValue(self.shader, self.loc_kernel_size, (&kernel_size as *const i32).cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_INT as i32);

            raylib_sys::BeginShaderMode(self.shader);
            draw_target(source, dest.texture.width as f32);
            raylib_sys::EndShaderMode();

            raylib_sys::EndBlendMode();
            raylib_sys::EndTextureMode();
        }
    }
}

fn location(shader: raylib_sys::Shader, name: &str) -> i32 {
    let loc = unsafe { raylib_sys::GetShaderLocation(shader, c_str_leaky(name)) };
    if loc == -1 {
        err!("Could not find '{}' in the bloom blur shader", name);
    }
    loc
}
