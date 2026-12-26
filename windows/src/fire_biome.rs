// The fire biome: the English village allotment presentation for pushable-block stages (docs/fire-biome.md).
//
// Pattern (drawn from FireBiomeColorsConfig in style.ini, so the art is hot-tunable):
// - path (Floor): pale Cotswold flagstones where blocks can be pushed;
// - bed (NoBlock): dark tilled vegetable beds, walkable but blocks can't be pushed onto them;
// - wall: hedgerow with chicken wire and timber posts;
// - fire (Lava): a recessed trench of animated red/orange/yellow flames, bridged by a pushed teal iron crate;
// - block/bridge: weathered allotment-teal painted iron crates.
// Everything here reads-only; animation comes from the tick passed in from the client.

use fields_iter::FieldsInspect;
use raylib_sys::Color;
use std::mem::MaybeUninit;

use crate::config_types::ConfigColor;
use crate::{lerp_color_rgba, BEIGE, BLACK, BROWN, DARKGREY, GREEN, GREEN_TREE, GREY, RED, SEA, WHITE, YELLOW};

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

    // Pushable teal iron crate.
    pub block_base: ConfigColor,
    pub block_light: ConfigColor,
    pub block_dark: ConfigColor,

    // Sunken bridge plate.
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

pub const FIRE_BIOME_VEG_FRAMES: usize = 6;
pub const FIRE_BIOME_BEAN_FRAMES: usize = 2;

unsafe fn rect(px: i32, py: i32, flipped: bool, x: i32, y: i32, w: i32, h: i32, col: Color) {
    unsafe {
        let rx = if flipped { 8 - x - w } else { x };
        raylib_sys::DrawRectangle(px + rx, py + y, w, h, col);
    }
}

// Pale hard flagstone path: subtle seams and a highlight on each slab. The checkerboard base is already drawn from
// RowColorsConfig.fire_biome_0/1; this adds the slab joints and keeps the surface calm for unoutlined toads.
pub unsafe fn draw_path_tile(px: i32, py: i32, col: i32, row: i32, base: Color, cfg: &FireBiomeColorsConfig) {
    unsafe {
        let alt = (col + row) & 1 == 0;
        let seam = lerp_color_rgba(base, *cfg.wall_dark, 0.16);
        let hi = lerp_color_rgba(base, *cfg.wall_light, 0.22);
        // Horizontal slab joint at the bottom of the tile.
        raylib_sys::DrawRectangle(px, py + 7, 8, 1, seam);
        // Alternating vertical joint, staggered so the slabs read as stone flags.
        if alt {
            raylib_sys::DrawRectangle(px + 7, py + 1, 1, 6, seam);
        }
        else {
            raylib_sys::DrawRectangle(px, py + 1, 1, 6, seam);
        }
        raylib_sys::DrawRectangle(px + 2, py + 1, 3, 1, hi);
    }
}

// Dark tilled vegetable bed: rich soil with furrows. Walkable, but blocks can't be pushed onto it. Crops are props
// spawned by the foliage pass.
pub unsafe fn draw_bed_tile(px: i32, py: i32, col: i32, row: i32, cfg: &FireBiomeColorsConfig) {
    unsafe {
        let base = if (col + row) & 1 == 0 { *cfg.no_block_0 } else { *cfg.no_block_1 };
        raylib_sys::DrawRectangle(px, py, 8, 8, base);
        // Furrow lines: enough texture to read as soft dug soil, not a stone path.
        raylib_sys::DrawRectangle(px, py + 3, 8, 1, *cfg.soil_furrow);
        raylib_sys::DrawRectangle(px, py + 7, 8, 1, *cfg.soil_furrow);
        // A tiny clod highlight in the soil so beds aren't a flat rectangle.
        if (col + row) & 1 == 0 {
            raylib_sys::DrawRectangle(px + 1, py + 1, 2, 1, lerp_color_rgba(base, *cfg.veg_light, 0.12));
        }
    }
}

// Summer hedgerow with chicken-wire crosshatch and a timber fence post: 3/4 walls like the game's hedges (bright
// top, 2px dark front face), but unmistakably an allotment fence line.
pub unsafe fn draw_wall_tile(px: i32, py: i32, col: i32, row: i32, cfg: &FireBiomeColorsConfig) {
    unsafe {
        raylib_sys::DrawRectangle(px, py, 8, 6, *cfg.wall_base);
        raylib_sys::DrawRectangle(px, py + 6, 8, 2, *cfg.wall_dark);

        // Hedge foliage mass, mottled slightly by column/row parity.
        let leaf = if (col + row) & 1 == 0 {
            lerp_color_rgba(*cfg.wall_base, GREEN, 0.22)
        }
        else {
            lerp_color_rgba(*cfg.wall_base, DARKGREY, 0.14)
        };
        raylib_sys::DrawRectangle(px + 2, py + 1, 6, 4, leaf);

        // Chicken-wire crosshatch peeking through.
        let wire = lerp_color_rgba(*cfg.wall_light, GREY, 0.35);
        raylib_sys::DrawRectangle(px + 2, py + 2, 1, 1, wire);
        raylib_sys::DrawRectangle(px + 4, py + 4, 1, 1, wire);
        raylib_sys::DrawRectangle(px + 6, py + 2, 1, 1, wire);

        // Timber fence post at the left edge, with a warm bevel.
        raylib_sys::DrawRectangle(px, py, 2, 6, *cfg.wall_light);
        raylib_sys::DrawRectangle(px + 1, py + 1, 1, 5, lerp_color_rgba(*cfg.wall_light, BROWN, 0.55));
    }
}

// An animated fire trench tile. `top_of_fire` is true when the cell above is not fire, so the recessed dark lip is
// drawn along the top of the trench only.
pub unsafe fn draw_fire_tile(px: i32, py: i32, col: i32, row: i32, tick: i32, top_of_fire: bool, cfg: &FireBiomeColorsConfig) {
    unsafe {
        raylib_sys::DrawRectangle(px, py, 8, 8, *cfg.char_bed);

        let start_y = if top_of_fire { 2 } else { 0 };
        if top_of_fire {
            // Recessed 2px dark lip at the top of the trench, with a faint ember bounce under it.
            raylib_sys::DrawRectangle(px, py, 8, 2, *cfg.wall_dark);
            raylib_sys::DrawRectangle(px, py + 1, 8, 1, lerp_color_rgba(*cfg.wall_dark, *cfg.lava_0, 0.28));
        }

        // Hot bed.
        raylib_sys::DrawRectangle(px, py + start_y + 1, 8, 8 - start_y - 1, *cfg.lava_1);

        // Charred twigs / ash at the bottom edge.
        let twig_x = (col * 3 + row * 5).rem_euclid(5);
        raylib_sys::DrawRectangle(px + twig_x, py + 7, 3, 1, *cfg.char_bed);

        // Orange middle flame waves: one column per pixel, height animated by the tick.
        let phase = tick as f32 * 0.16 + col as f32 * 1.37 + row as f32 * 2.13;
        let max_h = 6 - start_y;
        for i in 0..8 {
            let wave = (phase + i as f32 * 0.9).sin();
            let h = (3.5 + wave * 2.0).round().clamp(2.0, max_h as f32) as i32;
            raylib_sys::DrawRectangle(px + i, py + 8 - h, 1, h, *cfg.lava_0);
        }

        // Bright yellow core tongues in the centre.
        let core_max = (4 - if top_of_fire { 1 } else { 0 }).max(1);
        let mut i = 1;
        while i < 7 {
            let flick = (phase * 1.4 + i as f32 * 1.7).sin();
            if flick > -0.2 {
                let h = (2.2 + flick * 1.8).round().clamp(1.0, core_max as f32) as i32;
                raylib_sys::DrawRectangle(px + i, py + 7 - h, 2, h, *cfg.lava_glow);
            }
            i += 2;
        }
    }
}

// Weathered allotment-teal painted iron tool-crate: crisp 1px dark outline, flat lid, handle and rivets. Reads as
// heavy metal that can be pushed in front of the fire.
pub unsafe fn draw_block(px: i32, py: i32, cfg: &FireBiomeColorsConfig) {
    unsafe {
        // Crisp 1px dark outline.
        raylib_sys::DrawRectangle(px, py, 8, 8, *cfg.block_dark);
        // Inner body.
        raylib_sys::DrawRectangle(px + 1, py + 1, 6, 6, *cfg.block_base);
        // Top highlight bevel and left edge.
        raylib_sys::DrawRectangle(px + 1, py + 1, 6, 1, *cfg.block_light);
        raylib_sys::DrawRectangle(px + 1, py + 2, 1, 4, *cfg.block_light);
        // Lid handle.
        raylib_sys::DrawRectangle(px + 3, py + 3, 2, 1, *cfg.block_dark);
        // Lower body shadow.
        raylib_sys::DrawRectangle(px + 1, py + 6, 6, 1, lerp_color_rgba(*cfg.block_base, BLACK, 0.30));
    }
}

// A pushed block that has smothered a fire tile into a crossing: sunken teal iron plate with a pulsing ember seam.
pub unsafe fn draw_bridge(px: i32, py: i32, tick: i32, cfg: &FireBiomeColorsConfig) {
    unsafe {
        let pulse = 0.7 + 0.3 * (tick as f32 * 0.14 + px as f32 * 0.2).sin();
        let seam = lerp_color_rgba(*cfg.lava_1, *cfg.bridge_ember, pulse);
        raylib_sys::DrawRectangle(px, py, 8, 8, seam);
        raylib_sys::DrawRectangle(px + 1, py + 1, 6, 6, *cfg.block_dark);
        raylib_sys::DrawRectangle(px + 1, py + 1, 6, 5, *cfg.bridge_base);
        raylib_sys::DrawRectangle(px + 2, py + 1, 4, 1, *cfg.bridge_light);
        raylib_sys::DrawRectangle(px + 2, py + 4, 4, 1, *cfg.bridge_light);
    }
}

// A crop on a vegetable bed tile: 6 variants (marrow, strawberries, show onions, cabbage, leeks, rhubarb). Drawn
// above the bed ground and below entities (prop dynamic_depth negative).
pub unsafe fn draw_veg_prop(px: i32, py: i32, variant: i32, flipped: bool, cfg: &FireBiomeColorsConfig) {
    unsafe {
        let v = variant.rem_euclid(FIRE_BIOME_VEG_FRAMES as i32);
        let green = *cfg.veg_green;
        let light = *cfg.veg_light;
        match v {
            0 => {
                // Giant prize marrow.
                rect(px, py, flipped, 1, 2, 6, 3, lerp_color_rgba(green, DARKGREY, 0.2));
                rect(px, py, flipped, 2, 3, 4, 1, YELLOW);
                rect(px, py, flipped, 6, 3, 1, 1, BROWN);
            }
            1 => {
                // Strawberry patch.
                rect(px, py, flipped, 1, 2, 5, 3, green);
                rect(px, py, flipped, 2, 4, 1, 1, RED);
                rect(px, py, flipped, 5, 3, 1, 1, RED);
            }
            2 => {
                // Show onions.
                rect(px, py, flipped, 2, 4, 2, 2, BEIGE);
                rect(px, py, flipped, 5, 4, 2, 2, BEIGE);
                rect(px, py, flipped, 2, 1, 1, 3, GREEN_TREE);
                rect(px, py, flipped, 5, 1, 1, 3, GREEN_TREE);
            }
            3 => {
                // Cabbage.
                rect(px, py, flipped, 2, 2, 4, 4, green);
                rect(px, py, flipped, 3, 3, 2, 2, light);
            }
            4 => {
                // Leeks.
                rect(px, py, flipped, 2, 4, 1, 2, WHITE);
                rect(px, py, flipped, 5, 4, 1, 2, WHITE);
                rect(px, py, flipped, 2, 1, 1, 3, lerp_color_rgba(GREEN, SEA, 0.35));
                rect(px, py, flipped, 5, 1, 1, 3, lerp_color_rgba(GREEN, SEA, 0.35));
                rect(px, py, flipped, 1, 1, 1, 1, green);
                rect(px, py, flipped, 6, 1, 1, 1, green);
            }
            _ => {
                // Rhubarb.
                rect(px, py, flipped, 3, 4, 2, 2, RED);
                rect(px, py, flipped, 1, 1, 6, 3, green);
                rect(px, py, flipped, 2, 2, 2, 1, light);
            }
        }
    }
}

// Runner beans climbing a bamboo A-frame: tall, leafy, scarlet flowers and hanging pods. Draws 12 pixels tall
// anchored at the wall/bed tile, extending up into the row above.
pub unsafe fn draw_runner_beans_prop(px: i32, py: i32, variant: i32, flipped: bool, cfg: &FireBiomeColorsConfig) {
    unsafe {
        let y = py - 4;
        let _ = variant;
        // Bamboo cane A-frame.
        rect(px, y, flipped, 1, 5, 1, 4, BEIGE);
        rect(px, y, flipped, 2, 3, 1, 3, BEIGE);
        rect(px, y, flipped, 6, 5, 1, 4, BEIGE);
        rect(px, y, flipped, 5, 3, 1, 3, BEIGE);
        rect(px, y, flipped, 3, 1, 2, 2, BEIGE);
        // Climbing vine foliage.
        let leaf = *cfg.veg_green;
        let light = *cfg.veg_light;
        rect(px, y, flipped, 1, 2, 6, 3, leaf);
        rect(px, y, flipped, 2, 5, 4, 2, leaf);
        rect(px, y, flipped, 2, 2, 2, 1, light);
        // Scarlet runner-bean flowers and green pods.
        rect(px, y, flipped, 2, 2, 1, 1, RED);
        rect(px, y, flipped, 5, 3, 1, 1, RED);
        rect(px, y, flipped, 3, 5, 1, 2, GREEN_TREE);
        rect(px, y, flipped, 5, 6, 1, 2, GREEN_TREE);
    }
}
