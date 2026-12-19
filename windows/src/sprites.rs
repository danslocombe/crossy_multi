use core::str;
use std::{collections::BTreeMap, mem::MaybeUninit};

use crossy_multi_core::math::V2;
use fields_iter::FieldsInspect;
use raylib_sys::Color;

use crate::config_types::ConfigColor;

// Outlines drawn round sprites (draw_outline_with_flip): players behind the raft's sail showing through it.
#[derive(Debug, Default, FieldsInspect)]
pub struct OutlineConfig {
    pub sail_cutout: bool,
    pub sail_cutout_color: ConfigColor,
    pub sail_cutout_opacity: f32,
}

pub static mut g_outline_config: MaybeUninit<OutlineConfig> = MaybeUninit::uninit();

pub fn outline_config() -> &'static OutlineConfig {
    unsafe { g_outline_config.assume_init_ref() }
}

// col at opacity (0 to 1) times its own alpha.
pub fn with_opacity(col: Color, opacity: f32) -> Color {
    let a = (col.a as f32 * opacity.clamp(0.0, 1.0)) as u8;
    Color { r: col.r, g: col.g, b: col.b, a }
}


static mut SPRITE_FRAMES: MaybeUninit<BTreeMap<String, Vec<raylib_sys::Texture2D>>> = MaybeUninit::uninit();

// Each frame's outline: the transparent pixels next to (not diagonal to) an opaque one, in white, on a
// texture 1px bigger than the frame on every side so it can go past the frame's edge. Drawn 1px up and left
// of the sprite and tinted. Same keys and frame order as SPRITE_FRAMES.
static mut SPRITE_OUTLINES: MaybeUninit<BTreeMap<String, Vec<raylib_sys::Texture2D>>> = MaybeUninit::uninit();

pub fn init_sprites() {
    unsafe {
        // @Perf should be enum instead of hashmap
        let map = BTreeMap::new();
        SPRITE_FRAMES = MaybeUninit::new(map);
        SPRITE_OUTLINES = MaybeUninit::new(BTreeMap::new());
        load_frames("spr_frog.png", None);
        load_frames("spr_frog_dead.png", None);
        load_frames("spr_frog_dialogue.png", Some(2));

        load_frames("spr_mouse.png", None);
        load_frames("spr_mouse_dead.png", None);
        load_frames("spr_mouse_dialogue_cute.png", Some(2));

        load_frames("spr_bird.png", None);
        load_frames("spr_bird_dead.png", None);
        load_frames("spr_bird_dialogue_cute.png", Some(2));

        load_frames("spr_snake.png", None);
        load_frames("spr_snake_dead.png", None);
        load_frames("spr_snake_dialogue.png", Some(2));

        load_frames("spr_duck.png", None);
        load_frames("spr_duck_dead.png", None);
        load_frames("spr_duck_dialogue.png", Some(2));

        load_frames("spr_mouse.png", None);
        load_frames("spr_mouse_dead.png", None);
        load_frames("spr_mouse_dialogue_cute.png", Some(2));

        load_frames("spr_woshette.png", None);
        load_frames("spr_woshette_dead.png", None);
        load_frames("spr_woshette_dialogue.png", Some(2));

        load_frames("spr_frog_alt.png", None);
        load_frames("spr_frog_alt_dead.png", None);
        load_frames("spr_frog_alt_dialogue.png", Some(2));

        load_frames("spr_frog_3.png", None);
        load_frames("spr_frog_3_dead.png", None);
        load_frames("spr_frog_3_dialogue.png", Some(2));

        load_frames("spr_sausage.png", None);
        load_frames("spr_sausage_dead.png", None);
        load_frames("spr_sausage_dialogue.png", Some(2));

        load_frames("spr_shadow.png", None);
        load_frames("spr_crown.png", None);

        load_frames("spr_block.png", None);
        load_frames("spr_barrier.png", None);

        load_frames("spr_foliage.png", Some(6));
        load_frames("spr_stand.png", Some(1));
        load_frames("spr_tree_top.png", Some(6));

        load_frames("spr_car_flipped.png", Some(4));
        load_frames("spr_log.png", None);

        load_frames("spr_dust.png", Some(4));
        load_frames("spr_bubble.png", Some(5));

        load_frames("spr_countdown.png", Some(4));
        load_frames("spr_winner.png", Some(1));
        load_frames("spr_no_winner.png", Some(1));
        load_frames("spr_champion.png", Some(1));
        load_frames("spr_roadtoads.png", Some(1));
        load_frames("spr_roadtoads_2.png", Some(1));

        load_frames("spr_wizard_hat.png", Some(1));

        load_frames("spr_raft.png", Some(1));
        load_frames("spr_raft_sail_frame.png", Some(1));

        load_frames("spr_font_linsenn_m5x7_numbers.png", Some(10));
        // Letters A to Z (wobble_font.rs), two frames of each.
        load_frames("spr_font_blob.png", Some(26));
        load_frames("spr_font_blob_2.png", Some(26));
        load_frames("spr_font_small.png", Some(26));
        load_frames("spr_font_small_2.png", Some(26));

        load_frames("spr_keys_arrows.png", Some(1));
        load_frames("spr_keys_wasd.png", Some(1));
        load_frames("spr_keys_gamepad.png", Some(1));

        load_frames("spr_fish.png", None);

        if (crate::DEMO) {
            load_frames("spr_demo_text.png", Some(1));
        }
    }
}

fn load_frames(filename: &str, p_frame_count: Option<usize>) {
    let full_path = format!("{}/sprites/{}", crate::resource_dir(), filename);
    let (frames, outlines) = unsafe { load_frames_unsafe(&full_path, p_frame_count) };

    let path = std::path::Path::new(&full_path);
    let mut name = path.file_stem().unwrap().to_str().unwrap();
    if name.starts_with("spr_") {
        name = &name["spr_".len()..];
    }
    unsafe {
        SPRITE_FRAMES.assume_init_mut().insert(name.to_owned(), frames);
        SPRITE_OUTLINES.assume_init_mut().insert(name.to_owned(), outlines);
    }
}

// The frames and their outlines.
unsafe fn load_frames_unsafe(filepath: &str, p_frame_count: Option<usize>) -> (Vec<raylib_sys::Texture2D>, Vec<raylib_sys::Texture2D>) { unsafe {
    let image = raylib_sys::LoadImage(crate::c_str_temp(filepath));

    let mut frame_count: usize = 0;
    if (p_frame_count == None) {
        frame_count = (image.width / image.height) as usize;
    }
    else {
        frame_count = p_frame_count.unwrap();
    }

    let frame_w = image.width / (frame_count as i32);

    let mut frames = Vec::new();
    let mut outlines = Vec::new();
    for iu in 0..frame_count {
        let i = iu as i32;
        let xoff: f32 = (i * frame_w) as f32;
        let frame_image = raylib_sys::ImageFromImage(
            image,
            raylib_sys::Rectangle {
                x: xoff,
                y: 0.0,
                width: frame_w as f32,
                height: image.height as f32 });

        frames.push(raylib_sys::LoadTextureFromImage(frame_image));
        outlines.push(load_outline_texture(frame_image));

        raylib_sys::UnloadImage(frame_image);
    }

    raylib_sys::UnloadImage(image);
    (frames, outlines)
}}

unsafe fn load_outline_texture(frame: raylib_sys::Image) -> raylib_sys::Texture2D { unsafe {
    let w = frame.width;
    let h = frame.height;
    let colors = raylib_sys::LoadImageColors(frame);
    let pixels = std::slice::from_raw_parts(colors, (w * h) as usize);

    let ow = w + 2;
    let oh = h + 2;
    let mut outline = vec![crate::config_types::TRANSPARENT; (ow * oh) as usize];
    for oy in 0..oh {
        for ox in 0..ow {
            // Outline pixel (ox, oy) is frame pixel (ox - 1, oy - 1).
            let x = ox - 1;
            let y = oy - 1;
            if opaque_at(pixels, w, h, x, y) {
                continue;
            }

            if opaque_at(pixels, w, h, x - 1, y)
                || opaque_at(pixels, w, h, x + 1, y)
                || opaque_at(pixels, w, h, x, y - 1)
                || opaque_at(pixels, w, h, x, y + 1)
            {
                outline[(oy * ow + ox) as usize] = crate::WHITE;
            }
        }
    }
    raylib_sys::UnloadImageColors(colors);

    // LoadTextureFromImage only copies the pixels, so the image can point at the Vec.
    let image = raylib_sys::Image {
        data: outline.as_mut_ptr() as *mut std::ffi::c_void,
        width: ow,
        height: oh,
        mipmaps: 1,
        format: raylib_sys::PixelFormat::PIXELFORMAT_UNCOMPRESSED_R8G8B8A8 as i32,
    };
    raylib_sys::LoadTextureFromImage(image)
}}

fn opaque_at(pixels: &[Color], w: i32, h: i32, x: i32, y: i32) -> bool {
    if x < 0 || y < 0 || x >= w || y >= h {
        return false;
    }
    pixels[(y * w + x) as usize].a > 0
}

pub fn get_sprite(name: &str) -> &[raylib_sys::Texture2D] {
    unsafe {
        let frames = SPRITE_FRAMES.assume_init_ref();
        let frame_vec = frames.get(name).unwrap_or_else(|| {
            println!("Could not find {}", name);
            frames.get("unknown").expect(&format!("Could not find {}", name))
        });
        &frame_vec[..]
    }
}

pub fn get_outline(name: &str) -> &[raylib_sys::Texture2D] {
    unsafe {
        let outlines = SPRITE_OUTLINES.assume_init_ref();
        let outline_vec = outlines.get(name).unwrap_or_else(|| {
            println!("Could not find {}", name);
            outlines.get("unknown").expect(&format!("Could not find {}", name))
        });
        &outline_vec[..]
    }
}

pub fn draw_p(name: &str, image_index: usize, p: V2) {
    draw(name, image_index, p.x, p.y);
}

pub fn draw(name: &str, image_index: usize, x: f32, y: f32) {
    let sprites = get_sprite(name);
    let frame_count = sprites.len();
    let spr = sprites[image_index % frame_count];
    unsafe {
        raylib_sys::DrawTexture(
            spr,
            x as i32,
            y as i32,
            crate::WHITE);
    }
}

pub fn draw_ex(name: &str, image_index: usize, pos: V2, rotation: f32, scale: f32) {
    let sprites = get_sprite(name);
    let frame_count = sprites.len();
    let spr = sprites[image_index % frame_count];
    unsafe {
        let rect = raylib_sys::Rectangle{
            x: 0.0,
            y: 0.0,
            width: spr.width as f32,
            height: spr.height as f32,
        };

        let dest = raylib_sys::Rectangle{
            x: pos.x,
            y: pos.y,
            width: spr.width as f32 * scale,
            height: spr.height as f32 * scale,
        };

        raylib_sys::DrawTexturePro(
            spr,
            rect,
            dest,
            raylib_sys::Vector2::new(spr.width as f32 * 0.5, spr.height as f32 * 0.5),
            rotation,
            crate::WHITE);
    }
}

pub fn draw_with_flip(name: &str, image_index: usize, x: f32, y: f32, x_flip: bool) {
    let sprites = get_sprite(name);
    let frame_count = sprites.len();
    let spr = sprites[image_index % frame_count];
    let x_flip_f = if x_flip {-1.0} else {1.0};
    let rect = raylib_sys::Rectangle{
        x: 0.0,
        y: 0.0,
        width: spr.width as f32 * x_flip_f,
        height: spr.height as f32,
    };

    let dest = raylib_sys::Rectangle{
        x,
        y,
        width: spr.width as f32,
        height: spr.height as f32,
    };

    unsafe {
        raylib_sys::DrawTexturePro(
            spr,
            rect,
            dest,
            raylib_sys::Vector2::zero(),
            0.0,
            crate::WHITE);
    }
}

pub fn draw_scaled(name: &str, image_index: usize, x: f32, y: f32, scale: f32) {
    draw_scaled_tinted(name, image_index, x, y, scale, crate::WHITE);
}

pub fn draw_scaled_tinted(name: &str, image_index: usize, x: f32, y: f32, scale: f32, tint: Color) {
    let sprite = get_sprite(name)[image_index];
    let rect = raylib_sys::Rectangle{
        x: 0.0,
        y: 0.0,
        width: sprite.width as f32,
        height: sprite.height as f32,
    };

    let dest = raylib_sys::Rectangle{
        x,
        y,
        width: sprite.width as f32 * scale,
        height: sprite.height as f32 * scale,
    };

    unsafe {
        raylib_sys::DrawTexturePro(
            sprite,
            rect,
            dest,
            raylib_sys::Vector2::zero(),
            0.0,
            tint);
    }
}
// The outline of a sprite drawn with draw_with_flip at (x, y), in col.
pub fn draw_outline_with_flip(name: &str, image_index: usize, x: f32, y: f32, x_flip: bool, col: Color) {
    let outline = get_outline(name)[image_index];
    let x_flip_f = if x_flip {-1.0} else {1.0};
    let rect = raylib_sys::Rectangle{
        x: 0.0,
        y: 0.0,
        width: outline.width as f32 * x_flip_f,
        height: outline.height as f32,
    };

    let dest = raylib_sys::Rectangle{
        x: x - 1.0,
        y: y - 1.0,
        width: outline.width as f32,
        height: outline.height as f32,
    };

    unsafe {
        raylib_sys::DrawTexturePro(
            outline,
            rect,
            dest,
            raylib_sys::Vector2::zero(),
            0.0,
            col);
    }
}
