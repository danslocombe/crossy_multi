// The fire biome: the English village allotment presentation for pushable-block stages (docs/fire-biome.md).
//
// Pattern (drawn from FireBiomeColorsConfig in style.ini, so the art is hot-tunable):
// - path (Floor): pale Cotswold flagstones where blocks can be pushed;
// - bed (NoBlock): dark tilled vegetable beds, walkable but blocks can't be pushed onto them;
// - wall: hedgerow with chicken wire and timber posts;
// - fire (Lava): a recessed trench of animated red/orange/yellow flames, smothered by a pushed compost sack;
// - block/bridge: a plump hessian compost sack (and flattened compost/sack bridge when it lands in the trench).
// Everything here reads-only; animation comes from the tick passed in from the client.

use fields_iter::FieldsInspect;
use raylib_sys::Color;
use std::mem::MaybeUninit;

use crate::config_types::ConfigColor;
use crate::{lerp_color_rgba, BEIGE, BROWN, DARKGREY, GREEN_TREE, RED};

#[derive(Debug, Default, FieldsInspect)]
pub struct FireBiomeColorsConfig {
    // Vegetable bed (NoBlock) soil and crop colours.
    pub no_block_0: ConfigColor,
    pub no_block_1: ConfigColor,
    pub soil_furrow: ConfigColor,
    pub veg_green: ConfigColor,
    pub veg_light: ConfigColor,

    // Hedgerow / chicken-wire wall.
    pub wall_base: ConfigColor,
    pub wall_light: ConfigColor,
    pub wall_dark: ConfigColor,

    // Pushable hessian compost sack.
    pub block_base: ConfigColor,
    pub block_light: ConfigColor,
    pub block_dark: ConfigColor,

    // Smothered compost bridge after the sack lands.
    pub bridge_base: ConfigColor,
    pub bridge_light: ConfigColor,
    pub bridge_ember: ConfigColor,

    // Fire trench.
    pub char_bed: ConfigColor,
    pub lava_0: ConfigColor,
    pub lava_1: ConfigColor,
    pub lava_glow: ConfigColor,
}

pub static mut g_fire_biome_colors_config: MaybeUninit<FireBiomeColorsConfig> = MaybeUninit::uninit();

pub fn fire_biome_colors_config() -> &'static FireBiomeColorsConfig {
    unsafe { g_fire_biome_colors_config.assume_init_ref() }
}

pub const FIRE_BIOME_VEG_FRAMES: usize = 4;
pub const FIRE_BIOME_BEAN_FRAMES: usize = 2;

unsafe fn rect(px: i32, py: i32, flipped: bool, x: i32, y: i32, w: i32, h: i32, col: Color) {
    unsafe {
        let rx = if flipped { 8 - x - w } else { x };
        raylib_sys::DrawRectangle(px + rx, py + y, w, h, col);
    }
}

// Pale hard flagstone path: the flat checkerboard already carries the surface (RowColorsConfig.fire_biome_0/1),
// with only an occasional faint stone fleck so it reads as calm hard ground without per-tile seams.
pub unsafe fn draw_path_tile(px: i32, py: i32, col: i32, row: i32, base: Color, cfg: &FireBiomeColorsConfig) {
    unsafe {
        if (col * 7 + row * 13).rem_euclid(4) == 0 {
            raylib_sys::DrawRectangle(px + 1, py + 2, 2, 1, lerp_color_rgba(base, *cfg.wall_dark, 0.08));
        }
    }
}

// Dark tilled vegetable bed: flat two-tone earth with one very soft furrow. Walkable, but blocks can't be pushed
// onto it. Crops are sparse muted props spawned by the foliage pass.
pub unsafe fn draw_bed_tile(px: i32, py: i32, col: i32, row: i32, cfg: &FireBiomeColorsConfig) {
    unsafe {
        let base = if (col + row) & 1 == 0 { *cfg.no_block_0 } else { *cfg.no_block_1 };
        raylib_sys::DrawRectangle(px, py, 8, 8, base);
        let furrow = lerp_color_rgba(base, *cfg.soil_furrow, 0.35);
        raylib_sys::DrawRectangle(px + 1, py + 4, 6, 1, furrow);
    }
}

// Quiet summer hedgerow: a solid 3/4 hedge mass matching the game's other hedges, with the 2px dark front face
// only at the bottom of the mass so stacked wall rows merge instead of turning into a plaid grid.
pub unsafe fn draw_wall_tile(px: i32, py: i32, col: i32, row: i32, bottom_of_wall: bool, cfg: &FireBiomeColorsConfig) {
    unsafe {
        let base = if (col + row) & 1 == 0 {
            *cfg.wall_base
        }
        else {
            lerp_color_rgba(*cfg.wall_base, *cfg.wall_dark, 0.10)
        };
        raylib_sys::DrawRectangle(px, py, 8, 8, base);
        // Faint leafy clumps, low contrast, so the hedge still has some texture at 160x160.
        let leaf = lerp_color_rgba(base, *cfg.wall_light, 0.08);
        if (col * 3 + row * 5).rem_euclid(5) == 0 {
            raylib_sys::DrawRectangle(px + 2, py + 2, 2, 1, leaf);
        }
        if bottom_of_wall {
            raylib_sys::DrawRectangle(px, py + 6, 8, 2, *cfg.wall_dark);
            // Occasional muted timber fence post, one every four bottom-edge tiles, never every tile.
            if (col + row * 2).rem_euclid(4) == 0 {
                raylib_sys::DrawRectangle(px, py + 4, 1, 3, *cfg.wall_light);
            }
        }
    }
}

// An animated fire trench tile. `top_of_fire` is true when the cell above is not fire, so the recessed dark lip is
// drawn along the top of the trench only; `bottom_of_fire` leaves a dark charred edge at the bottom of the pit.
pub unsafe fn draw_fire_tile(px: i32, py: i32, col: i32, row: i32, tick: i32, top_of_fire: bool, bottom_of_fire: bool, cfg: &FireBiomeColorsConfig) {
    unsafe {
        // Dark charred trench bed.
        raylib_sys::DrawRectangle(px, py, 8, 8, *cfg.char_bed);

        let start_y = if top_of_fire { 2 } else { 0 };
        if top_of_fire {
            // Recessed 2px dark lip at the top of the trench, with a faint ember bounce under it.
            raylib_sys::DrawRectangle(px, py, 8, 2, *cfg.wall_dark);
            raylib_sys::DrawRectangle(px, py + 1, 8, 1, lerp_color_rgba(*cfg.wall_dark, *cfg.lava_0, 0.28));
        }

        let flame_top = start_y + 1;
        let flame_bottom = if bottom_of_fire { 7 } else { 8 };
        if flame_bottom <= flame_top {
            return;
        }

        // Outer red flame bed: 2px-wide lobes with a gentle undulating top edge (no 1px stripes).
        let phase = tick as f32 * 0.16 + col as f32 * 1.37 + row as f32 * 2.13;
        for lobe in 0..4 {
            let wave = (phase + lobe as f32 * 1.7).sin();
            let off = if wave > 0.0 { 0 } else { 1 };
            let top = flame_top + off;
            if top < flame_bottom {
                raylib_sys::DrawRectangle(px + lobe * 2, py + top, 2, flame_bottom - top, *cfg.lava_0);
            }
        }

        // Orange mid-flame band, inset from the red rim.
        let orange_y = flame_top + 1;
        let orange_bottom = if bottom_of_fire { flame_bottom } else { flame_bottom - 1 };
        if orange_bottom > orange_y {
            raylib_sys::DrawRectangle(px + 1, py + orange_y, 6, orange_bottom - orange_y, *cfg.lava_1);
        }

        // Lower-centre yellow hot spots, flickering between two positions.
        let core_y = (orange_bottom - 2).max(orange_y);
        if orange_bottom > core_y {
            let core_x = 3 + if (phase * 1.4).sin() > 0.0 { 0 } else { 1 };
            raylib_sys::DrawRectangle(px + core_x, py + core_y, 2, (orange_bottom - core_y).min(2), *cfg.lava_glow);
        }
    }
}

// Plump hessian compost sack: a tied neck, bulging burlap body, dark outline, pale side highlight and a small
// green sprout label. Lighter/warmer than the teal crate but still clearly outlined against path and beds.
pub unsafe fn draw_block(px: i32, py: i32, cfg: &FireBiomeColorsConfig) {
    unsafe {
        let dark = *cfg.block_dark;
        let base = *cfg.block_base;
        let light = *cfg.block_light;

        // Dark silhouette: gathered neck at the top, rounded body below.
        raylib_sys::DrawRectangle(px + 2, py, 4, 1, dark);
        raylib_sys::DrawRectangle(px + 1, py + 1, 6, 1, dark);
        raylib_sys::DrawRectangle(px, py + 2, 8, 5, dark);
        raylib_sys::DrawRectangle(px + 1, py + 7, 6, 1, dark);

        // Burlap body.
        raylib_sys::DrawRectangle(px + 2, py + 1, 4, 1, base);
        raylib_sys::DrawRectangle(px + 1, py + 2, 6, 5, base);

        // Tie round the gathered neck.
        raylib_sys::DrawRectangle(px + 2, py + 1, 1, 1, dark);
        raylib_sys::DrawRectangle(px + 5, py + 1, 1, 1, dark);
        raylib_sys::DrawRectangle(px + 3, py + 1, 1, 1, light);

        // Pale highlight down the left edge and a gentle crease on the right.
        raylib_sys::DrawRectangle(px + 1, py + 2, 1, 4, light);
        let crease = lerp_color_rgba(base, dark, 0.30);
        raylib_sys::DrawRectangle(px + 6, py + 3, 1, 2, crease);
        raylib_sys::DrawRectangle(px + 5, py + 6, 1, 1, crease);

        // Printed sprout label: a small green leaf on the sack.
        raylib_sys::DrawRectangle(px + 3, py + 4, 2, 2, *cfg.veg_green);
        raylib_sys::DrawRectangle(px + 4, py + 4, 1, 1, *cfg.veg_light);
    }
}

// A compost sack pushed onto a flame: the sack flattens and its compost smothers the fire into a crossing, with a
// dim ember seam around the edge and the hessian flap still showing.
pub unsafe fn draw_bridge(px: i32, py: i32, tick: i32, cfg: &FireBiomeColorsConfig) {
    unsafe {
        let pulse = 0.7 + 0.3 * (tick as f32 * 0.14 + px as f32 * 0.2).sin();
        let seam = lerp_color_rgba(*cfg.char_bed, *cfg.bridge_ember, pulse * 0.65);
        raylib_sys::DrawRectangle(px, py, 8, 8, seam);
        raylib_sys::DrawRectangle(px + 1, py + 1, 6, 6, *cfg.block_dark);
        raylib_sys::DrawRectangle(px + 1, py + 1, 6, 5, *cfg.bridge_base);
        // Flattened hessian sack flap and folds.
        raylib_sys::DrawRectangle(px + 2, py + 1, 4, 1, *cfg.bridge_light);
        raylib_sys::DrawRectangle(px + 1, py + 4, 2, 1, *cfg.bridge_light);
        raylib_sys::DrawRectangle(px + 5, py + 3, 1, 2, *cfg.bridge_light);
    }
}

// A quiet crop on a vegetable bed tile: 4 low-profile muted variants (cabbage rosette, marrow, leafy berry
// tuft, sprouting shoot), all low contrast so they sit behind unoutlined toads like meadow foliage.
pub unsafe fn draw_veg_prop(px: i32, py: i32, variant: i32, flipped: bool, cfg: &FireBiomeColorsConfig) {
    unsafe {
        let v = variant.rem_euclid(FIRE_BIOME_VEG_FRAMES as i32);
        let green = *cfg.veg_green;
        let light = *cfg.veg_light;
        let berry = lerp_color_rgba(RED, BROWN, 0.55);
        let bulb = lerp_color_rgba(BEIGE, BROWN, 0.5);
        match v {
            0 => {
                // Cabbage rosette.
                rect(px, py, flipped, 2, 2, 4, 4, green);
                rect(px, py, flipped, 3, 3, 2, 2, light);
            }
            1 => {
                // Low marrow nestled in the soil.
                rect(px, py, flipped, 1, 3, 6, 3, lerp_color_rgba(green, DARKGREY, 0.25));
                rect(px, py, flipped, 2, 4, 3, 1, light);
            }
            2 => {
                // Leafy berry tuft with one muted berry dot.
                rect(px, py, flipped, 1, 2, 5, 3, green);
                rect(px, py, flipped, 2, 5, 3, 1, lerp_color_rgba(green, DARKGREY, 0.25));
                rect(px, py, flipped, 4, 4, 1, 1, berry);
            }
            _ => {
                // Small sprouting shoot.
                rect(px, py, flipped, 3, 3, 2, 3, green);
                rect(px, py, flipped, 2, 2, 1, 1, light);
                rect(px, py, flipped, 5, 2, 1, 1, light);
                rect(px, py, flipped, 3, 5, 2, 1, bulb);
            }
        }
    }
}

// Runner beans climbing a bamboo cane frame: contained inside its 8x8 wall tile, muted canes and one red blossom
// pixel so it stays an accent, not noise.
pub unsafe fn draw_runner_beans_prop(px: i32, py: i32, variant: i32, flipped: bool, cfg: &FireBiomeColorsConfig) {
    unsafe {
        let cane = lerp_color_rgba(BEIGE, BROWN, 0.45);
        let leaf = *cfg.veg_green;
        let light = *cfg.veg_light;
        let blossom = lerp_color_rgba(RED, BROWN, 0.35);
        let pod = lerp_color_rgba(GREEN_TREE, *cfg.veg_green, 0.55);
        let v = variant.rem_euclid(FIRE_BIOME_BEAN_FRAMES as i32);
        if v == 0 {
            rect(px, py, flipped, 1, 5, 1, 3, cane);
            rect(px, py, flipped, 6, 5, 1, 3, cane);
            rect(px, py, flipped, 3, 1, 2, 2, cane);
        }
        else {
            rect(px, py, flipped, 2, 4, 1, 4, cane);
            rect(px, py, flipped, 5, 4, 1, 4, cane);
            rect(px, py, flipped, 3, 1, 2, 2, cane);
        }
        rect(px, py, flipped, 2, 2, 4, 2, leaf);
        rect(px, py, flipped, 2, 4, 3, 2, leaf);
        rect(px, py, flipped, 3, 2, 1, 1, light);
        rect(px, py, flipped, 4, 3, 1, 1, blossom);
        rect(px, py, flipped, 5, 5, 1, 2, pod);
    }
}
