// Bloom, ported from Crunda (client/src/framebuffer_shader.rs, BloomLightBlurShader). Things that glow draw light
// into the light target (bloom_scale times the framebuffer's size) in Client::draw_bloom_prepass; it's blurred
// with bloom_lightblur.fs (horizontal into blur_tmp, vertical back into light, so no pass reads the target it
// writes) and composite.fs adds it over the screen, so it shows in screen captures but not framebuffer ones.
// On by default (`set bloom off` to compare). Emitters: crowns (Crown::draw_glow), the light on bots' antennas
// (Antenna::draw_glow). For particles and pickups later.
//
// Visual only: nothing here feeds back into the game.

use std::mem::MaybeUninit;

use crossy_multi_core::math::V2;
use fields_iter::FieldsInspect;

use crate::c_str_leaky;

#[derive(Debug, Default, FieldsInspect)]
pub struct BloomConfig {
    pub enabled: bool,
    // How much of the blurred light composite.fs adds.
    pub blend: f32,
    // Light target size per framebuffer pixel: 1 blurs in game pixels (chunky), 4 is smooth.
    pub scale: i32,
    // Blur: kernel_size taps each side (max 8), blur_step game pixels apart.
    pub blur_step: f32,
    pub kernel_size: i32,

    // Emitters. Opacity 0 turns one off.
    pub crown_glow_opacity: f32,
    // The light on the end of bots' antennas (antenna.rs).
    pub antenna_glow_opacity: f32,
    // The flies minigame's prize (the golden fly): a circle of prize_glow_radius pixels behind it.
    pub prize_glow_opacity: f32,
    pub prize_glow_radius: f32,
    pub prize_glow_color: crate::config_types::ConfigColor,
    // The fire biome's fire trench / embers: a warm circle behind each burning cell (no glow over a bridged cell).
    pub fire_glow_opacity: f32,
    pub fire_glow_radius: f32,
    pub fire_glow_color: crate::config_types::ConfigColor,
}

pub static mut g_bloom_config: MaybeUninit<BloomConfig> = MaybeUninit::uninit();

pub fn bloom_config() -> &'static BloomConfig {
    unsafe { g_bloom_config.assume_init_ref() }
}

pub struct Bloom {
    blur_shader: BlurShader,
    light: Option<raylib_sys::RenderTexture2D>,
    blur_tmp: Option<raylib_sys::RenderTexture2D>,
    scale: i32,
}

impl Bloom {
    pub fn load() -> Self {
        Self {
            blur_shader: BlurShader::load(),
            light: None,
            blur_tmp: None,
            scale: 0,
        }
    }

    // (Re)creates the targets when the scale changes. Call before drawing.
    pub fn prepare(&mut self) {
        let scale = bloom_config().scale.clamp(1, 8);
        if self.light.is_some() && scale == self.scale {
            return;
        }

        unsafe {
            // Queued draws may still read the old targets.
            raylib_sys::rlDrawRenderBatchActive();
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

    pub fn light_target(&self) -> raylib_sys::RenderTexture2D {
        self.light.expect("Bloom::prepare first")
    }

    pub fn scale(&self) -> i32 {
        self.scale
    }

    // The blurred light for composite.fs, and how much of it to add.
    pub fn light(&self) -> (raylib_sys::Texture2D, f32) {
        let cfg = bloom_config();
        let blend = if cfg.enabled { cfg.blend.max(0.0) } else { 0.0 };
        (self.light_target().texture, blend)
    }

    // Blurs the light target in place, horizontally into blur_tmp then vertically back.
    pub fn blur(&self) {
        let cfg = bloom_config();
        let light = self.light_target();
        let tmp = self.blur_tmp.expect("Bloom::prepare first");
        let step = cfg.blur_step.max(0.0) * self.scale as f32;
        let kernel = cfg.kernel_size.clamp(0, 8);

        self.blur_shader.pass(light, tmp, V2::new(1.0, 0.0), step, kernel);
        self.blur_shader.pass(tmp, light, V2::new(0.0, 1.0), step, kernel);
    }
}

// Not crate::WHITE, which is the palette's warm white (fff1e8) and would tint the copies.
const PURE_WHITE: raylib_sys::Color = raylib_sys::Color { r: 255, g: 255, b: 255, a: 255 };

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
            PURE_WHITE);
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
