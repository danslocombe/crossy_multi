// Draws the 160x160 framebuffer to the window through the CRT screen shader (resources/shaders/composite.fs).
// Ported from Crunda's client/src/framebuffer_shader.rs (CompositeShader and FramebufferShaderConfig), without
// the fluid, noise dump and transition passes Road Toads doesn't have. The bloom light comes from lighting.rs.

use std::mem::MaybeUninit;

use fields_iter::FieldsInspect;

use crate::{c_str_leaky, FrameBufferToScreenInfo, WHITE};

#[derive(Debug, Default, FieldsInspect)]
pub struct ScreenShaderConfig {
    // Disturbance (jitter, colour noise, white bars) per unit of VisualEffects::noise.
    pub noise_amp_mult: f32,
    // Disturbance below start does nothing, ramping up to full effect at full.
    pub shader_amp_effect_start: f32,
    pub shader_amp_effect_full: f32,
    pub jitter_effect_mult: f32,
    // Per-line colour noise: base whenever there's any disturbance, plus mult per unit.
    pub color_effect_base: f32,
    pub color_effect_mult: f32,

    // Steady CRT look.
    pub crt_horizontal_pixel_blur_amp: f32,
    // Bright pixels bleed sideways.
    pub crt_brightness_bleed_amp: f32,
    // Red and blue offset sideways, in source pixels.
    pub crt_rgb_convergence_amp: f32,
    // One scanline per game row.
    pub crt_scanline_amp: f32,
    // RGB stripes, crt_mask_pixel_size screen pixels wide each.
    pub crt_aperture_grille_amp: f32,
    pub crt_mask_pixel_size: f32,
    // Brightness to make up for the scanlines and grille darkening.
    pub crt_mask_gain: f32,
    pub crt_tone_curve_amp: f32,

    // Edge darkening, 0 to 1.
    pub vignette_strength: f32,
    // Width of the black border the screen curve cuts off, in uv.
    pub border_size: f32,
}

pub static mut g_screen_shader_config: MaybeUninit<ScreenShaderConfig> = MaybeUninit::uninit();

pub fn screen_shader_config() -> &'static ScreenShaderConfig {
    unsafe { g_screen_shader_config.assume_init_ref() }
}

pub struct ScreenShader {
    shader: raylib_sys::Shader,
    loc_i_time: i32,
    loc_amp: i32,
    loc_light_texture: i32,
    loc_bloom_blend: i32,
    loc_jitter_effect_mult: i32,
    loc_shader_amp_effect_start: i32,
    loc_shader_amp_effect_full: i32,
    loc_crt_horizontal_pixel_blur_amp: i32,
    loc_crt_brightness_bleed_amp: i32,
    loc_crt_rgb_convergence_amp: i32,
    loc_crt_scanline_amp: i32,
    loc_crt_aperture_grille_amp: i32,
    loc_crt_mask_pixel_size: i32,
    loc_crt_mask_gain: i32,
    loc_crt_tone_curve_amp: i32,
    loc_color_effect_base: i32,
    loc_color_effect_mult: i32,
    loc_vignette_strength: i32,
    loc_border_size: i32,
}

impl ScreenShader {
    pub fn load() -> Self {
        let path = format!("{}/shaders/composite.fs", crate::resource_dir());
        let shader = unsafe { raylib_sys::LoadShader(std::ptr::null(), c_str_leaky(&path)) };
        if shader.id == unsafe { raylib_sys::rlGetShaderIdDefault() } || shader.locs.is_null() {
            err!("Could not load screen shader {}", path);
        }

        Self {
            shader,
            loc_i_time: location(shader, "iTime"),
            loc_amp: location(shader, "amp"),
            loc_light_texture: location(shader, "lightTexture"),
            loc_bloom_blend: location(shader, "bloomBlend"),
            loc_jitter_effect_mult: location(shader, "jitterEffectMult"),
            loc_shader_amp_effect_start: location(shader, "shaderAmpEffectStart"),
            loc_shader_amp_effect_full: location(shader, "shaderAmpEffectFull"),
            loc_crt_horizontal_pixel_blur_amp: location(shader, "crtHorizontalPixelBlurAmp"),
            loc_crt_brightness_bleed_amp: location(shader, "crtBrightnessBleedAmp"),
            loc_crt_rgb_convergence_amp: location(shader, "crtRgbConvergenceAmp"),
            loc_crt_scanline_amp: location(shader, "crtScanlineAmp"),
            loc_crt_aperture_grille_amp: location(shader, "crtApertureGrilleAmp"),
            loc_crt_mask_pixel_size: location(shader, "crtMaskPixelSize"),
            loc_crt_mask_gain: location(shader, "crtMaskGain"),
            loc_crt_tone_curve_amp: location(shader, "crtToneCurveAmp"),
            loc_color_effect_base: location(shader, "colorEffectBase"),
            loc_color_effect_mult: location(shader, "colorEffectMult"),
            loc_vignette_strength: location(shader, "vignetteStrength"),
            loc_border_size: location(shader, "borderSize"),
        }
    }

    // Draws the framebuffer to the window through the shader. `noise` is VisualEffects::noise; the player's
    // settings turn off the CRT look (crt), the edge darkening (vignette) and the disturbance (flashing).
    // light_texture is the blurred bloom light, added at bloom_blend.
    pub fn draw_framebuffer(&self, i_time: i32, noise: f32, texture: raylib_sys::Texture, light_texture: raylib_sys::Texture, bloom_blend: f32, mapping_info: &FrameBufferToScreenInfo) {
        let cfg = screen_shader_config();
        let settings = crate::settings::get();

        let mut amp = noise * cfg.noise_amp_mult;
        if !settings.flashing || !settings.crt {
            amp = 0.0;
        }

        let crt = if settings.crt { 1.0 } else { 0.0 };
        let vignette = if settings.vignette { cfg.vignette_strength } else { 0.0 };

        set_int(self.shader, self.loc_i_time, i_time);
        set_float(self.shader, self.loc_amp, amp);
        set_float(self.shader, self.loc_bloom_blend, bloom_blend);
        set_float(self.shader, self.loc_jitter_effect_mult, cfg.jitter_effect_mult);
        set_float(self.shader, self.loc_shader_amp_effect_start, cfg.shader_amp_effect_start.max(0.0));
        set_float(self.shader, self.loc_shader_amp_effect_full, cfg.shader_amp_effect_full.max(0.0));
        set_float(self.shader, self.loc_crt_horizontal_pixel_blur_amp, crt * cfg.crt_horizontal_pixel_blur_amp.max(0.0));
        set_float(self.shader, self.loc_crt_brightness_bleed_amp, crt * cfg.crt_brightness_bleed_amp.max(0.0));
        set_float(self.shader, self.loc_crt_rgb_convergence_amp, crt * cfg.crt_rgb_convergence_amp.max(0.0));
        set_float(self.shader, self.loc_crt_scanline_amp, crt * cfg.crt_scanline_amp.max(0.0));
        set_float(self.shader, self.loc_crt_aperture_grille_amp, crt * cfg.crt_aperture_grille_amp.max(0.0));
        set_float(self.shader, self.loc_crt_mask_pixel_size, cfg.crt_mask_pixel_size.max(1.0));
        set_float(self.shader, self.loc_crt_mask_gain, crt * cfg.crt_mask_gain.max(0.0));
        set_float(self.shader, self.loc_crt_tone_curve_amp, crt * cfg.crt_tone_curve_amp.max(0.0));
        set_float(self.shader, self.loc_color_effect_base, cfg.color_effect_base);
        set_float(self.shader, self.loc_color_effect_mult, cfg.color_effect_mult);
        set_float(self.shader, self.loc_vignette_strength, vignette);
        set_float(self.shader, self.loc_border_size, cfg.border_size);

        unsafe {
            raylib_sys::BeginShaderMode(self.shader);
            raylib_sys::SetShaderValueTexture(self.shader, self.loc_light_texture, light_texture);
            raylib_sys::DrawTexturePro(texture, mapping_info.source, mapping_info.destination, raylib_sys::Vector2 { x: 0.0, y: 0.0 }, 0.0, WHITE);
            raylib_sys::EndShaderMode();
        }
    }
}

fn location(shader: raylib_sys::Shader, name: &str) -> i32 {
    let loc = unsafe { raylib_sys::GetShaderLocation(shader, c_str_leaky(name)) };
    if loc == -1 {
        err!("Could not find '{}' in the screen shader", name);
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
