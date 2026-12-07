// The debug events overlay (debug_events.rs): a graph of each timed block's time over the last frames, with each
// one's mean, max and 99th percentile, and the 16.7ms (60fps) line. Toggled with F1; PageUp/PageDown pick a block,
// Insert shows or hides it, Home all of them.
// Ported from Crunda's client/src/draw_analysis.rs; keep it close so changes port across. Differences are marked
// "Road Toads:".

use std::mem::MaybeUninit;

use crossy_multi_core::math::{AARectangle, V2};
use fields_iter::FieldsInspect;

use crate::{c_str_temp, debug_events::{Analysis, LabeledEventType}};

#[derive(Default, Debug, FieldsInspect)]
pub struct DrawAnalysisConfig {
    pub graph_rect: AARectangle,

    pub background_y_offset: f32,
    pub background_height_offset: f32,
    pub background_alpha: u8,

    pub label_y_offset: f32,
    pub label_spacing: f32,
    pub label_time_x_offset: f32,
    // Road Toads: raylib's default font at this size (Crunda draws Roboto).
    pub font_size: i32,

    pub hue_multiplier: usize,
    pub hue_divisor: usize,
    pub hue_saturation: f32,
    pub hue_value: f32,

    pub cursor_fade_period: f32,
    pub mean_samples: i32,
}

pub static mut g_draw_analysis_config: MaybeUninit<DrawAnalysisConfig> = MaybeUninit::uninit();

pub fn draw_analysis_config() -> &'static DrawAnalysisConfig {
    unsafe { g_draw_analysis_config.assume_init_ref() }
}

// Road Toads: text in raylib's default font.
fn draw_text(text: &str, pos: V2, size: i32, col: raylib_sys::Color) {
    unsafe {
        raylib_sys::DrawText(c_str_temp(text), pos.x as i32, pos.y as i32, size, col);
    }
}

pub fn draw_analysis(analysis: &Analysis) {
    let config = draw_analysis_config();
    if analysis.buckets.is_empty() {
        return;
    }

    let screen_w = unsafe { raylib_sys::GetScreenWidth() as f32 };
    let screen_h = unsafe { raylib_sys::GetScreenHeight() as f32 };

    let black_transluscent = raylib_sys::Color {
        r: 0,
        g: 0,
        b: 0,
        a: config.background_alpha,
    };

    // Road Toads: AARectangle has no * V2 here.
    let graph_rect = AARectangle {
        x: config.graph_rect.x * screen_w,
        y: config.graph_rect.y * screen_h,
        w: config.graph_rect.w * screen_w,
        h: config.graph_rect.h * screen_h,
    };

    unsafe {
        raylib_sys::DrawRectangleRec(raylib_sys::Rectangle {
            x: graph_rect.x,
            y: graph_rect.y - config.background_y_offset,
            width: graph_rect.w,
            height: graph_rect.h + config.background_height_offset,
        }, black_transluscent);
    }

    let mut max: f32 = 0.0;
    for bucket in analysis.buckets.iter() {
        max = max.max(bucket.max());
    }

    for (bucket_i, bucket) in analysis.buckets.iter().enumerate() {
        let h = (bucket_i * config.hue_multiplier) % config.hue_divisor.max(1);
        let hue = h as f32 / config.hue_divisor.max(1) as f32;

        // Road Toads: raylib's HSV.
        let mut color = unsafe { raylib_sys::ColorFromHSV(hue * 360.0, config.hue_saturation, config.hue_value) };

        if analysis.selected == Some(bucket_i) {
            let cursor_col_lerp_t = 0.5 + 0.5 *
                (analysis.t_for_fade as f32 / config.cursor_fade_period).cos();
            color = crate::lerp_color_rgba(color, crate::WHITE, cursor_col_lerp_t);
        }

        if bucket.visible {
            let buffer_size = bucket.series.ring_buffer.size();
            let mut prev = raylib_sys::Vector2 { x: 0.0, y: 0.0 };
            for i in 0..buffer_size {
                let sample = bucket.series.ring_buffer.get(-(i as i32));
                let sample_norm = sample / max;

                let x_n = 1.0 - (i as f32 / buffer_size as f32);
                let x = graph_rect.x + x_n * graph_rect.w;

                let y = graph_rect.y + (1.0 - sample_norm) * graph_rect.h;

                let p = raylib_sys::Vector2 { x, y };

                if i != 0 {
                    unsafe {
                        raylib_sys::DrawLineV(p, prev, color);
                    }
                }

                prev = p;
            }
        } else {
            color = crate::lerp_color_rgba(color, crate::GREY, 0.5);
        }

        let xx = graph_rect.x;
        let yy = (graph_rect.y + graph_rect.h) + config.label_y_offset + bucket_i as f32 * config.label_spacing;

        let name_string = format!("{} [{}]", bucket.name, if bucket.visible {"x"} else {" "});
        draw_text(&name_string, V2::new(xx, yy), config.font_size, color);

        let time_string = format!(
            "{:.3}ms  max:{:.1}ms  p99:{:.1}ms",
            bucket.mean_over(config.mean_samples) * 1000.0,
            bucket.max_over(config.mean_samples) * 1000.0,
            bucket.percentile_over(config.mean_samples, 99.0) * 1000.0,
        );
        draw_text(&time_string, V2::new(xx + config.label_time_x_offset, yy), config.font_size, color);
    }

    // Draw 16.7ms (60fps) threshold line
    if max > 0.0 {
        let threshold = 0.0167;
        let threshold_norm = threshold / max;
        if threshold_norm <= 1.0 {
            let y = graph_rect.y + (1.0 - threshold_norm) * graph_rect.h;
            let threshold_color = raylib_sys::Color { r: 255, g: 80, b: 80, a: 120 };
            unsafe {
                raylib_sys::DrawLineV(
                    raylib_sys::Vector2 { x: graph_rect.x, y },
                    raylib_sys::Vector2 { x: graph_rect.x + graph_rect.w, y },
                    threshold_color,
                );
            }
            draw_text("16.7ms", V2::new(graph_rect.x + graph_rect.w - 50.0, y - 12.0), config.font_size, threshold_color);
        }
    }

    let t_max = analysis.buckets[0].series.ring_buffer.size();
    for e in analysis.labeled_events.iter()
    {
        let t_offset = analysis.t - e.t;
        let x_norm = 1.0 - t_offset as f32 / t_max as f32;

        if x_norm < 0.0 || x_norm > 1.0 {
            continue;
        }

        let xx = graph_rect.x + graph_rect.w * x_norm;
        let yy = graph_rect.y + graph_rect.h * -0.2;

        let (col, text) = match e.event_type {
            LabeledEventType::ResetLevel => {
                (crate::GREEN, "reset")
            },
            LabeledEventType::GotoLevel(level) => {
                (crate::ORANGE, level)
            },
            LabeledEventType::Custom(x) => {
                (crate::SEA, x)
            },
        };

        unsafe {
            raylib_sys::DrawCircleV(raylib_sys::Vector2 { x: xx, y: yy }, 4.0, col);
        }
        draw_text(text, V2::new(xx + 10.0, yy), config.font_size, col);
    }
}
