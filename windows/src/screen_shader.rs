// Draws the 160x160 framebuffer to the window through the CRT screen shader (resources/shaders/composite.fs).
// Ported from Crunda's client/src/framebuffer_shader.rs (CompositeShader and FramebufferShaderConfig), without
// the fluid, noise dump and transition passes Road Toads doesn't have. The bloom light comes from bloom.rs.
// GlitchShader (resources/shaders/glitch.fs) is Crunda's glitch pass, run on the framebuffer before this.

use std::mem::MaybeUninit;

use fields_iter::FieldsInspect;
use froggy_rand::FroggyRand;

use crate::config_types::{ConfigColor, NAMED_COLORS};
use crate::{c_str_leaky, FrameBufferToScreenInfo, BLACK, WHITE};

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

    // Glitch pass (glitch.fs), driven by VisualEffects::tear / VisualEffects::palette_scramble.
    pub glitch_enabled: bool,
    pub tear_band_rows: i32,
    pub tear_band_chance: f32,
    pub tear_shift_px: f32,
    pub tear_row_glitch: f32,
    pub tear_smear_chance: f32,
    pub tear_copy_rows: i32,
    pub tear_segment_min_px: f32,
    pub palette_scramble_match_dist: f32,
    pub palette_scramble_include_black: bool,
    pub palette_scramble_color_0: ConfigColor,
    pub palette_scramble_color_1: ConfigColor,
    pub palette_scramble_color_2: ConfigColor,
}

pub static mut g_screen_shader_config: MaybeUninit<ScreenShaderConfig> = MaybeUninit::uninit();

pub fn screen_shader_config() -> &'static ScreenShaderConfig {
    unsafe { g_screen_shader_config.assume_init_ref() }
}

// The look of the whole picture: the screen shader multiplies the game's colour by tint, amount of the way from white.
#[derive(Debug, Default, FieldsInspect)]
pub struct ColorGradeConfig {
    pub tint: ConfigColor,
    pub amount: f32,
}

pub static mut g_color_grade_config: MaybeUninit<ColorGradeConfig> = MaybeUninit::uninit();

pub fn color_grade_config() -> &'static ColorGradeConfig {
    unsafe { g_color_grade_config.assume_init_ref() }
}

// The multiplier for each channel, 0 to 1.
fn color_grade() -> [f32; 3] {
    let cfg = color_grade_config();
    let amount = cfg.amount.clamp(0.0, 1.0);
    let tint = *cfg.tint;
    [
        1.0 + (tint.r as f32 / 255.0 - 1.0) * amount,
        1.0 + (tint.g as f32 / 255.0 - 1.0) * amount,
        1.0 + (tint.b as f32 / 255.0 - 1.0) * amount,
    ]
}

pub struct ScreenShader {
    shader: raylib_sys::Shader,
    loc_i_time: i32,
    loc_amp: i32,
    loc_light_texture: i32,
    loc_bloom_blend: i32,
    loc_color_grade: i32,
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
            loc_color_grade: location(shader, "colorGrade"),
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
        let grade = color_grade();
        unsafe {
            raylib_sys::SetShaderValue(self.shader, self.loc_color_grade, grade.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC3 as i32);
        }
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

/// Glitch inputs for one frame, from VisualEffects.
#[derive(Clone, Copy, Default)]
pub struct GlitchParams {
    /// 0..1 strength of the torn bands.
    pub tear: f32,
    /// Number of random palette remaps to roll this frame.
    pub palette_scramble: f32,
}

const GLITCH_MAX_PALETTE: usize = NAMED_COLORS.len();

pub struct GlitchShader {
    shader: raylib_sys::Shader,
    // Road Toads: the pass reads a copy of the framebuffer and draws back into it, so everything after
    // (captures, gif frames, the screen shader) sees the glitched frame.
    copy: raylib_sys::RenderTexture2D,
    loc_i_time: i32,
    loc_tear: i32,
    loc_tear_band_rows: i32,
    loc_tear_band_chance: i32,
    loc_tear_shift_px: i32,
    loc_tear_row_glitch: i32,
    loc_tear_smear_chance: i32,
    loc_tear_copy_rows: i32,
    loc_tear_segment_min_px: i32,
    loc_palette_count: i32,
    loc_palette: i32,
    loc_palette_to: i32,
    loc_palette_match_dist: i32,
}

impl GlitchShader {
    pub fn load() -> Self {
        let path = format!("{}/shaders/glitch.fs", crate::resource_dir());
        let shader = unsafe { raylib_sys::LoadShader(std::ptr::null(), c_str_leaky(&path)) };
        if shader.id == unsafe { raylib_sys::rlGetShaderIdDefault() } || shader.locs.is_null() {
            err!("Could not load glitch shader {}", path);
        }

        Self {
            shader,
            copy: unsafe { raylib_sys::LoadRenderTexture(160, 160) },
            loc_i_time: location(shader, "iTime"),
            loc_tear: location(shader, "tear"),
            loc_tear_band_rows: location(shader, "tearBandRows"),
            loc_tear_band_chance: location(shader, "tearBandChance"),
            loc_tear_shift_px: location(shader, "tearShiftPx"),
            loc_tear_row_glitch: location(shader, "tearRowGlitch"),
            loc_tear_smear_chance: location(shader, "tearSmearChance"),
            loc_tear_copy_rows: location(shader, "tearCopyRows"),
            loc_tear_segment_min_px: location(shader, "tearSegmentMinPx"),
            loc_palette_count: location(shader, "paletteCount"),
            loc_palette: location(shader, "palette"),
            loc_palette_to: location(shader, "paletteTo"),
            loc_palette_match_dist: location(shader, "paletteMatchDist"),
        }
    }

    /// Roll this frame's palette remaps, PICO-8 style: `count` times, pick a random palette entry and map
    /// it to one of the scramble colours. Later rolls on the same entry win. Writes every entry's colour
    /// into `palette` and its remap into `to` (alpha 1 if it has one).
    fn roll_palette(i_time: i32, count: usize, palette: &mut [f32], to: &mut [f32]) {
        let config = screen_shader_config();
        let targets = [
            *config.palette_scramble_color_0,
            *config.palette_scramble_color_1,
            *config.palette_scramble_color_2,
        ];

        // NAMED_COLORS[0] is BLACK.
        let first = if config.palette_scramble_include_black { 0 } else { 1 };

        let mut remap: [Option<raylib_sys::Color>; GLITCH_MAX_PALETTE] = [None; GLITCH_MAX_PALETTE];
        let rand = FroggyRand::new(i_time as u64);
        for i in 0..count {
            let index = rand.gen_usize_range((i, "palette_index"), first, GLITCH_MAX_PALETTE - 1);
            let target = rand.gen_usize_range((i, "palette_target"), 0, targets.len() - 1);
            remap[index] = Some(targets[target]);
        }

        for i in 0..GLITCH_MAX_PALETTE {
            let source = NAMED_COLORS[i].1;
            palette[i * 3] = source.r as f32 / 255.0;
            palette[i * 3 + 1] = source.g as f32 / 255.0;
            palette[i * 3 + 2] = source.b as f32 / 255.0;
            if let Some(target) = remap[i] {
                to[i * 4] = target.r as f32 / 255.0;
                to[i * 4 + 1] = target.g as f32 / 255.0;
                to[i * 4 + 2] = target.b as f32 / 255.0;
                to[i * 4 + 3] = 1.0;
            }
        }
    }

    /// Whether there's anything to do this frame, after the player's settings: none of it with flashing off.
    /// Road Toads: Crunda only turns off the palette scramble with flashing off; here the tear goes too, as
    /// the screen shader's disturbance does.
    pub fn active(params: GlitchParams) -> bool {
        let config = screen_shader_config();
        let settings = crate::settings::get();
        config.glitch_enabled && settings.flashing && (params.tear > 0.001 || params.palette_scramble >= 1.0)
    }

    /// Glitches the framebuffer in place. Only call when active().
    pub fn run(&self, i_time: i32, params: GlitchParams, framebuffer: raylib_sys::RenderTexture2D) {
        let config = screen_shader_config();

        let mut palette = [0.0f32; GLITCH_MAX_PALETTE * 3];
        let mut palette_to = [0.0f32; GLITCH_MAX_PALETTE * 4];
        Self::roll_palette(i_time, params.palette_scramble as usize, &mut palette, &mut palette_to);

        unsafe {
            // Both copies replace what's there, alpha and all: the framebuffer has partly transparent pixels
            // (the screen shader ignores alpha), and blending them over the clear would darken them.
            raylib_sys::rlSetBlendFactors(1, 0, 0x8006);
            raylib_sys::BeginBlendMode(raylib_sys::BlendMode::BLEND_CUSTOM as i32);

            // Render textures are stored upside down: each copy flips, so two copies put it back.
            let w = framebuffer.texture.width as f32;
            let h = framebuffer.texture.height as f32;
            let source = raylib_sys::Rectangle { x: 0.0, y: 0.0, width: w, height: -h };
            let dest = raylib_sys::Rectangle { x: 0.0, y: 0.0, width: w, height: h };
            let origin = raylib_sys::Vector2 { x: 0.0, y: 0.0 };
            // Not crate::WHITE (PICO-8's cream): the default shader multiplies by the tint.
            let untinted = raylib_sys::Color { r: 255, g: 255, b: 255, a: 255 };

            raylib_sys::BeginTextureMode(self.copy);
            raylib_sys::ClearBackground(BLACK);
            raylib_sys::DrawTexturePro(framebuffer.texture, source, dest, origin, 0.0, untinted);
            raylib_sys::EndTextureMode();

            raylib_sys::BeginTextureMode(framebuffer);
            raylib_sys::ClearBackground(BLACK);

            set_int(self.shader, self.loc_i_time, i_time);
            set_float(self.shader, self.loc_tear, params.tear);
            set_int(self.shader, self.loc_tear_band_rows, config.tear_band_rows);
            set_float(self.shader, self.loc_tear_band_chance, config.tear_band_chance);
            set_float(self.shader, self.loc_tear_shift_px, config.tear_shift_px);
            set_float(self.shader, self.loc_tear_row_glitch, config.tear_row_glitch);
            set_float(self.shader, self.loc_tear_smear_chance, config.tear_smear_chance);
            set_int(self.shader, self.loc_tear_copy_rows, config.tear_copy_rows);
            set_float(self.shader, self.loc_tear_segment_min_px, config.tear_segment_min_px);
            set_int(self.shader, self.loc_palette_count, GLITCH_MAX_PALETTE as i32);
            set_float(self.shader, self.loc_palette_match_dist, config.palette_scramble_match_dist);
            raylib_sys::SetShaderValueV(
                self.shader,
                self.loc_palette,
                palette.as_ptr().cast(),
                raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC3 as i32,
                GLITCH_MAX_PALETTE as i32,
            );
            raylib_sys::SetShaderValueV(
                self.shader,
                self.loc_palette_to,
                palette_to.as_ptr().cast(),
                raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC4 as i32,
                GLITCH_MAX_PALETTE as i32,
            );

            raylib_sys::BeginShaderMode(self.shader);
            raylib_sys::DrawTexturePro(self.copy.texture, source, dest, origin, 0.0, untinted);
            raylib_sys::EndShaderMode();

            raylib_sys::EndTextureMode();
            raylib_sys::EndBlendMode();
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
