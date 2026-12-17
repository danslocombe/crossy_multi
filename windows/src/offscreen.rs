// Players off the screen but still alive (below it, until they fall past the kill line; or carried off a side on a
// log): their sprite in a bubble at the edge of the screen, with an arrow pointing to where they are. Drawn in screen
// space over the world (Client::draw, after the world's camera).

use std::mem::MaybeUninit;

use crossy_multi_core::math::V2;
use fields_iter::FieldsInspect;

use crate::config_types::ConfigColor;
use crate::entities::EntityContainer;
use crate::player_local::PlayerLocal;
use crate::sprites;

#[derive(Debug, Default, FieldsInspect)]
pub struct OffscreenConfig {
    // The bubble: its radius, and how far its centre is kept in from the screen's edges.
    pub radius: f32,
    pub margin: f32,
    pub fill_color: ConfigColor,
    // The arrow on its rim pointing to the player: how far it sticks out, and how wide its base is. The rim and arrow
    // are in the player's colour.
    pub arrow_len: f32,
    pub arrow_width: f32,
}

pub static mut g_offscreen_config: MaybeUninit<OffscreenConfig> = MaybeUninit::uninit();

pub fn offscreen_config() -> &'static OffscreenConfig {
    unsafe { g_offscreen_config.assume_init_ref() }
}

const SCREEN_PX: f32 = 160.0;

// The last margin that was good (check_config).
static mut g_good_margin: f32 = 0.0;

// After every config apply (config::check_values): the bubble's centre is kept margin in from each edge, so a
// margin past half the screen (or not a number) puts the range backwards: clamp panics when drawing. Logs it and
// keeps the last good one.
pub fn check_config() {
    unsafe {
        let cfg = g_offscreen_config.assume_init_mut();
        if cfg.margin.is_finite() && cfg.margin >= 0.0 && cfg.margin <= SCREEN_PX * 0.5 {
            g_good_margin = cfg.margin;
        }
        else {
            err!("[OffscreenConfig] margin = {} must be 0 to {} (half the screen), keeping {}", cfg.margin, SCREEN_PX * 0.5, g_good_margin);
            cfg.margin = g_good_margin;
        }
    }
}
// Player sprites are 8 pixels square.
const SPRITE_PX: f32 = 8.0;

fn to_vector2(v: V2) -> raylib_sys::Vector2 {
    raylib_sys::Vector2 { x: v.x, y: v.y }
}

// camera: the world position of the screen's top left.
pub fn draw(players: &EntityContainer<PlayerLocal>, camera: V2) {
    let cfg = offscreen_config();
    for player in players.inner.iter() {
        if !player.is_drawn() {
            continue;
        }

        // Where the sprite is drawn, on the screen.
        let top_left = V2::new(player.pos.x * 8.0, player.pos.y * 8.0 - 2.0 + player.water_drop) - camera;
        let y_buffer = 16.0;
        let off = top_left.x + SPRITE_PX <= 0.0 || top_left.x >= SCREEN_PX || top_left.y + SPRITE_PX  <= 0.0 || top_left.y + y_buffer >= SCREEN_PX;
        if !off {
            continue;
        }

        let centre = top_left + V2::new(SPRITE_PX * 0.5, SPRITE_PX * 0.5);
        let bubble = V2::new(
            centre.x.clamp(cfg.margin, SCREEN_PX - cfg.margin).round(),
            centre.y.clamp(cfg.margin, SCREEN_PX - cfg.margin).round());

        let rim = player.skin.color;
        let to_player = centre - bubble;
        let dist = (to_player.x * to_player.x + to_player.y * to_player.y).sqrt();

        unsafe {
            if dist > 0.0 {
                let dir = V2::new(to_player.x / dist, to_player.y / dist);
                let side = V2::new(-dir.y, dir.x);
                let tip = bubble + dir * (cfg.radius + cfg.arrow_len);
                let base = bubble + dir * (cfg.radius - 1.0);
                let a = base + side * (cfg.arrow_width * 0.5);
                let b = base - side * (cfg.arrow_width * 0.5);
                // raylib draws triangles given counter-clockwise (on screen, y down): either order, one shows.
                raylib_sys::DrawTriangle(to_vector2(tip), to_vector2(a), to_vector2(b), rim);
                raylib_sys::DrawTriangle(to_vector2(tip), to_vector2(b), to_vector2(a), rim);
            }

            raylib_sys::DrawCircleV(to_vector2(bubble), cfg.radius + 1.0, rim);
            raylib_sys::DrawCircleV(to_vector2(bubble), cfg.radius, *cfg.fill_color);
        }

        let sprite_pos = bubble - V2::new(SPRITE_PX * 0.5, SPRITE_PX * 0.5);
        sprites::draw_with_flip(&player.skin.sprite, player.image_index as usize, sprite_pos.x, sprite_pos.y, player.x_flip);
    }
}
