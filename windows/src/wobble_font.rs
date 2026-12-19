// Text in sprite letters that wobble (two frames of each letter, swapped every 8 ticks). Ported from Crunda's
// core/src/draw/font/wobble_font.rs; keep it close so later changes port across. Differences are marked
// "Road Toads:". Letters only (A to Z, either case): anything else is a gap the width of the last letter.

use crossy_multi_core::math::V2;

use crate::sprites::get_sprite;

pub const FONT_BLOB : WobbleFont = WobbleFont {
    font_spr_0: "font_blob",
    font_spr_1: "font_blob_2",
};

pub const FONT_SMALL : WobbleFont = WobbleFont {
    font_spr_0: "font_small",
    font_spr_1: "font_small_2",
};

pub struct WobbleFont {
    pub font_spr_0: &'static str,
    pub font_spr_1: &'static str,
}

// Road Toads: the gap after each letter (Crunda's spacing_x).
const SPACING_X: f32 = 1.5;

impl WobbleFont {
    // Road Toads: t (ticks: which of the two frames) is passed in; Crunda reads a global.
    pub fn get_sprite(&self, c : char, t: i32) -> Option<&raylib_sys::Texture2D> {
        let mut index: Option<usize> = None;
        if c.is_ascii_lowercase() {
            index = Some(c as usize - 'a' as usize);
        }
        if c.is_ascii_uppercase() {
            index = Some(c as usize - 'A' as usize);
        }

        if let Some(i) = index {
            let spr_set = if (t / 8 % 2 == 0) {
                get_sprite(self.font_spr_0)
            }
            else {
                get_sprite(self.font_spr_1)
            };

            if spr_set.len() > i {
                Some(&spr_set[i])
            }
            else {
                None
            }
        }
        else {
            None
        }
    }

    // Draws s with its top left at pos; returns where the next letter would go.
    pub fn draw(&self, s: &str, mut pos: V2, t: i32) -> V2 {
        let mut last_nonempty_w: f32 = 0.0;

        for c in s.chars() {
            let sprite = self.get_sprite(c, t);
            if let Some(texture) = sprite {
                // Get texture dimensions for positioning
                let texture_width = (*texture).width as f32;
                last_nonempty_w = texture_width;

                // Untinted.
                let no_tint = raylib_sys::Color { r: 255, g: 255, b: 255, a: 255 };
                unsafe {
                    raylib_sys::DrawTexture(*texture, pos.x as i32, pos.y as i32, no_tint);
                }
            }

            pos.x += last_nonempty_w;
            pos.x += SPACING_X;
        }

        pos
    }

    // Road Toads: how wide draw draws s (to centre it), and how tall a line is.
    pub fn width(&self, s: &str) -> f32 {
        let mut width: f32 = 0.0;
        let mut last_nonempty_w: f32 = 0.0;
        for c in s.chars() {
            if let Some(texture) = self.get_sprite(c, 0) {
                last_nonempty_w = texture.width as f32;
            }
            width += last_nonempty_w + SPACING_X;
        }
        (width - SPACING_X).max(0.0)
    }

    pub fn height(&self) -> f32 {
        match get_sprite(self.font_spr_0).first() {
            Some(texture) => texture.height as f32,
            None => 0.0,
        }
    }

    // Road Toads: each line of s ('\n' between) centred on centre_x, the first line's top at y.
    pub fn draw_centered(&self, s: &str, centre_x: f32, y: f32, t: i32) {
        let line_height = self.height() + 2.0;
        let mut y = y;
        for line in s.split('\n') {
            let x = (centre_x - self.width(line) * 0.5).round();
            self.draw(line, V2::new(x, y), t);
            y += line_height;
        }
    }
}
