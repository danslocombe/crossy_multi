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
use froggy_rand::{FroggyGenArgs, FroggyRand};
use raylib_sys::Color;
use std::mem::MaybeUninit;

use crossy_multi_core::map::{Map, RowType};
use crossy_multi_core::map::block_stage::BlockStageCell;
use crossy_multi_core::math::V2;

use crate::config_types::ConfigColor;
use crate::grass::GrassStalk;
use crate::player_local::PlayerLocal;
use crate::rope::RopeWorld;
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

// The charred base of a fire trench tile. The animated flames are drawn later, after the heat shimmer, by
// draw_fire_flames_tile so the shimmer bends the ground and trench but not the flames themselves.
pub unsafe fn draw_fire_tile(px: i32, py: i32, top_of_fire: bool, cfg: &FireBiomeColorsConfig) {
    unsafe {
        raylib_sys::DrawRectangle(px, py, 8, 8, *cfg.char_bed);
        if top_of_fire {
            // Recessed 2px dark lip at the top of the trench, with a faint ember bounce under it.
            raylib_sys::DrawRectangle(px, py, 8, 2, *cfg.wall_dark);
            raylib_sys::DrawRectangle(px, py + 1, 8, 1, lerp_color_rgba(*cfg.wall_dark, *cfg.lava_0, 0.28));
        }
    }
}

// Cohesive animated flames over a fire trench tile: three depth layers (red back, orange mid, yellow front)
// computed per pixel from swaying, tapering tongues of noise in global x, so flames curl, overlap and taper to
// pointed tips instead of reading as a flat vertical-column sine texture.
pub unsafe fn draw_fire_flames_tile(px: i32, py: i32, col: i32, row: i32, tick: i32, top_of_fire: bool, bottom_of_fire: bool, cfg: &FireBiomeColorsConfig) {
    unsafe {
        let start_y = if top_of_fire { 1 } else { 0 };
        let base_y = if bottom_of_fire { 7 } else { 8 };
        if base_y <= start_y + 1 {
            return;
        }
        // Top-row tongues lick a few pixels above the rim; lower rows fill their tile.
        let max_h = if top_of_fire {
            base_y as f32 - start_y as f32 + 4.0
        }
        else {
            (base_y - start_y) as f32
        };
        let t = tick as f32;

        // layer: (height fraction, color, phase, sway, speed)
        let colors = [*cfg.lava_0, *cfg.lava_1, *cfg.lava_glow];
        let heights = [1.0, 0.72, 0.46];
        let phases = [0.0, 1.7, 3.1];
        let sways = [1.9, 1.5, 1.1];
        let speeds = [0.16, 0.23, 0.31];

        for layer in 0..3 {
            let layer_h = max_h * heights[layer];
            let max_px = layer_h.floor().max(1.0) as i32;
            let color = colors[layer];
            let phase = phases[layer];
            let sway_amp = sways[layer];
            let speed = speeds[layer];

            for hp in 1..=max_px {
                let h = (hp as f32 - 0.5) / layer_h;
                if h > 1.0 {
                    continue;
                }
                let y = py + base_y - hp;
                for xi in 0..8 {
                    let wx = (col * 8 + xi) as f32;
                    let wy = (row * 8) as f32;
                    // Sway grows with height so tongues lean and curl, anchored at the trench base.
                    let sway = (h * h) * sway_amp * (t * speed + phase + wx * 0.22 + wy * 0.03).sin()
                        + h * sway_amp * 0.35 * (t * (speed * 1.7) + hp as f32 * 0.55 + wx * 0.45 + phase * 1.7).sin();
                    let sx = wx + sway;
                    let lobe_1 = 0.5 + 0.5 * (sx * 0.78 + t * 0.17 + phase + h * 0.5).sin();
                    let lobe_2 = 0.5 + 0.5 * (sx * 1.83 - t * 0.23 + phase * 2.1 - h * 0.9).sin();
                    let n = lobe_1 * 0.65 + lobe_2 * 0.35;
                    let threshold = 0.10 + 0.82 * h;
                    if n > threshold {
                        raylib_sys::DrawRectangle(px + xi, y, 1, 1, color);
                    }
                    // A few white-hot pixels low in the front layer.
                    if layer == 2 && h < 0.42 && n > threshold + 0.24 {
                        raylib_sys::DrawRectangle(px + xi, y, 1, 1, lerp_color_rgba(color, crate::WHITE, 0.55));
                    }
                }
            }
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


// Foliage for the fire biome (effects.ini [FireBiomeFoliageConfig]): rope stalks for leafy vegetables in the beds and
// runner-bean vines on cane frames along the walls, swaying in the breeze and brushed by players like GrassField.
#[derive(Debug, Default, FieldsInspect)]
pub struct FireBiomeFoliageConfig {
    pub enabled: bool,

    // Leafy vegetable clumps on NoBlock bed tiles.
    pub veg_chance: f32,
    pub veg_stalks: FroggyGenArgs,
    pub veg_length: FroggyGenArgs,
    pub veg_spread: f32,
    pub veg_jitter: f32,
    pub veg_root_x: FroggyGenArgs,
    pub veg_root_y: FroggyGenArgs,
    pub veg_color_b_chance: f32,

    // Runner beans climbing cane frames on Wall tiles.
    pub bean_chance: f32,
    pub bean_stalks: FroggyGenArgs,
    pub bean_length: FroggyGenArgs,
    pub bean_spread: f32,
    pub bean_jitter: f32,

    // Standing/sway (same model as GrassConfig).
    pub stand: f32,
    pub stand_falloff: f32,
    pub drag: f32,
    pub breeze_amp: f32,
    pub breeze_period: f32,
    pub breeze_wavelength: f32,
    pub segment_len: f32,

    // Players part/push the bed plants and shove them when landing.
    pub player_offset: V2,
    pub player_radius: f32,
    pub player_push: f32,
    pub player_sweep: f32,
    pub land_radius: f32,
    pub land_push: f32,
}

pub static mut g_fire_biome_foliage_config: MaybeUninit<FireBiomeFoliageConfig> = MaybeUninit::uninit();

pub fn fire_biome_foliage_config() -> &'static FireBiomeFoliageConfig {
    unsafe { g_fire_biome_foliage_config.assume_init_ref() }
}

struct SeenPlayer {
    entity_id: i32,
    moving: bool,
    pos: V2,
}

enum FoliageKind {
    Veg { color_b: bool },
    BeanCane,
    BeanVine { seed: i32 },
}

struct FoliageStalk {
    stalk: GrassStalk,
    kind: FoliageKind,
}

struct FireFoliageRow {
    row: i32,
    rope_world: RopeWorld,
    stalks: Vec<FoliageStalk>,
}

pub struct FireBiomeFoliage {
    rows: Vec<FireFoliageRow>,
    seen_players: Vec<SeenPlayer>,
    t: i32,
}

impl FireBiomeFoliage {
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            seen_players: Vec::new(),
            t: 0,
        }
    }

    pub fn tick(&mut self, map: &Map, round_id: u8, screen_y: i32, players: &[PlayerLocal]) {
        let cfg = fire_biome_foliage_config();
        self.t += 1;
        if !cfg.enabled {
            self.rows.clear();
            self.seen_players.clear();
            return;
        }

        self.populate(map, round_id, screen_y);

        let mut feet = Vec::new();
        let mut landings = Vec::new();
        let mut seen = Vec::with_capacity(players.len());
        for player in players.iter() {
            let mut was_moving = player.moving;
            let mut prev_pos = player.pos;
            for prev in self.seen_players.iter() {
                if prev.entity_id == player.entity_id {
                    was_moving = prev.moving;
                    prev_pos = prev.pos;
                }
            }
            seen.push(SeenPlayer { entity_id: player.entity_id, moving: player.moving, pos: player.pos });
            if !player.is_drawn() || player.water_drop > 0.0 {
                continue;
            }
            let foot = player.pos * 8.0 + cfg.player_offset;
            let mut moved = (player.pos - prev_pos) * 8.0;
            if moved.mag() > 4.0 {
                moved = V2::default();
            }
            feet.push((foot, moved));
            if was_moving && !player.moving {
                landings.push(foot);
            }
        }
        self.seen_players = seen;

        let breeze_phase = if cfg.breeze_period > 0.0 { self.t as f32 / cfg.breeze_period * std::f32::consts::TAU } else { 0.0 };
        let breeze_k = if cfg.breeze_wavelength > 0.0 { std::f32::consts::TAU / cfg.breeze_wavelength } else { 0.0 };

        for row in self.rows.iter_mut() {
            let rope_world = &mut row.rope_world;
            for foliage in row.stalks.iter() {
                foliage.stalk.stand(rope_world, foliage.stalk.rest_dir, cfg.stand, cfg.stand_falloff);
                let root = foliage.stalk.root(rope_world);
                let breeze = (breeze_phase - root.x * breeze_k).sin() * cfg.breeze_amp;
                let n = foliage.stalk.child_ids.len() as f32;
                for (i, &id) in foliage.stalk.child_ids.iter().enumerate() {
                    let node = &mut rope_world.nodes[id];
                    let reach = (i + 1) as f32 / n;
                    node.pos.x += breeze * reach;
                    for &(foot, moved) in feet.iter() {
                        push_away(&mut node.pos, foot, cfg.player_radius, cfg.player_push * reach);
                        if cfg.player_radius > 0.0 {
                            let d = node.pos.dist(foot);
                            if d < cfg.player_radius {
                                node.pos += moved * (cfg.player_sweep * (1.0 - d / cfg.player_radius) * reach);
                            }
                        }
                    }
                    for landing in landings.iter() {
                        push_away(&mut node.pos, *landing, cfg.land_radius, cfg.land_push * reach);
                    }
                    node.damp(cfg.drag.clamp(0.0, 1.0));
                }
            }
            rope_world.tick(1.0);
        }
    }

    fn populate(&mut self, map: &Map, round_id: u8, screen_y: i32) {
        let first = screen_y - 1;
        let last = (screen_y + 21).min(19);

        let mut kept = Vec::with_capacity(self.rows.len());
        for row in self.rows.drain(..) {
            if row.row >= first && row.row <= last {
                kept.push(row);
            }
        }
        self.rows = kept;

        for row in first..=last {
            let mut have = false;
            for existing in self.rows.iter() {
                if existing.row == row {
                    have = true;
                    break;
                }
            }
            if have {
                continue;
            }
            match &map.get_row(round_id, row).row_type {
                RowType::BlockStage(descr) => {
                    let rand = FroggyRand::from_hash((map.get_seed(), round_id, row, "fire_biome_foliage"));
                    let row_foliage = grow_foliage_row(row, descr.cells, rand);
                    if !row_foliage.stalks.is_empty() {
                        self.rows.push(row_foliage);
                    }
                }
                _ => {}
            }
        }
    }

    // All fire biome foliage behind the entities (on the ground after the tiles, before the players).
    pub unsafe fn draw(&self) {
        unsafe {
            let cfg = fire_biome_foliage_config();
            if !cfg.enabled {
                return;
            }
            let colors = fire_biome_colors_config();
            let veg_green = *colors.veg_green;
            let veg_light = *colors.veg_light;
            let cane_base = lerp_color_rgba(BEIGE, BROWN, 0.45);
            let cane_tip = lerp_color_rgba(BEIGE, BROWN, 0.25);
            let flower = lerp_color_rgba(RED, BROWN, 0.35);
            let pod = lerp_color_rgba(GREEN_TREE, veg_green, 0.55);

            for row in self.rows.iter() {
                for foliage in row.stalks.iter() {
                    match foliage.kind {
                        FoliageKind::Veg { color_b } => {
                            let (base, tip) = if color_b {
                                (lerp_color_rgba(veg_green, DARKGREY, 0.28), lerp_color_rgba(veg_light, GREEN_TREE, 0.35))
                            }
                            else {
                                (veg_green, veg_light)
                            };
                            foliage.stalk.draw(&row.rope_world, base, tip);
                        }
                        FoliageKind::BeanCane => {
                            foliage.stalk.draw(&row.rope_world, cane_base, cane_tip);
                        }
                        FoliageKind::BeanVine { seed } => {
                            foliage.stalk.draw(&row.rope_world, veg_green, veg_light);
                            for (i, &id) in foliage.stalk.child_ids.iter().enumerate() {
                                let pos = row.rope_world.nodes[id].pos;
                                let px = pos.x.floor() as i32;
                                let py = pos.y.floor() as i32;
                                let k = i as i32 + seed;
                                if k.rem_euclid(4) == 0 {
                                    raylib_sys::DrawRectangle(px, py, 2, 1, flower);
                                }
                                else if k.rem_euclid(5) == 2 {
                                    raylib_sys::DrawRectangle(px, py, 1, 2, pod);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn push_away(pos: &mut V2, from: V2, radius: f32, push: f32) {
    if radius <= 0.0 {
        return;
    }
    let away = *pos - from;
    let d = away.mag();
    if d < radius && d > 0.01 {
        *pos += away.norm() * (push * (1.0 - d / radius));
    }
}

fn grow_foliage_row(row: i32, cells: crossy_multi_core::map::block_stage::BlockStageCells, rand: FroggyRand) -> FireFoliageRow {
    let cfg = fire_biome_foliage_config();
    let mut out = FireFoliageRow {
        row,
        rope_world: RopeWorld::default(),
        stalks: Vec::new(),
    };

    for x in 0..20 {
        let cell_rand = rand.subrand(x);
        match cells.cell(x) {
            BlockStageCell::NoBlock => {
                if cell_rand.gen_unit("veg") >= cfg.veg_chance {
                    continue;
                }
                let root = V2::new(
                    x as f32 * 8.0 + cell_rand.gen_args("root_x", cfg.veg_root_x).floor() + 0.5,
                    row as f32 * 8.0 + cell_rand.gen_args("root_y", cfg.veg_root_y).floor() + 0.5,
                );
                let color_b = cell_rand.gen_unit("color_b") < cfg.veg_color_b_chance;
                let stalks = cell_rand.gen_args("stalks", cfg.veg_stalks).round().max(1.0) as i32;
                for s in 0..stalks {
                    let rand = cell_rand.subrand(("veg_stalk", s));
                    let across = if stalks > 1 { s as f32 / (stalks - 1) as f32 * 2.0 - 1.0 } else { 0.0 };
                    let angle = across * cfg.veg_spread + (rand.gen_unit("jitter") * 2.0 - 1.0) * cfg.veg_jitter;
                    let dir = V2::new(angle.sin(), -angle.cos());
                    let length = rand.gen_args("length", cfg.veg_length);
                    if length < 1.0 {
                        continue;
                    }
                    let segments = (length / cfg.segment_len.max(0.5)).round().max(1.0);
                    let segment_len = length / segments;
                    out.stalks.push(FoliageStalk {
                        stalk: GrassStalk::create(&mut out.rope_world, root, dir, segments as usize, segment_len),
                        kind: FoliageKind::Veg { color_b },
                    });
                }
            }
            BlockStageCell::Wall => {
                // Runner-bean frames only along the side hedges, not on the top/bottom wall runs.
                if x > 2 && x < 17 {
                    continue;
                }
                if cell_rand.gen_unit("beans") >= cfg.bean_chance {
                    continue;
                }
                let root = V2::new(
                    x as f32 * 8.0 + 4.0 + (cell_rand.gen_unit("bean_root_x") * 2.0 - 1.0),
                    row as f32 * 8.0 + 7.0,
                );
                let cane_length = cell_rand.gen_args("bean_cane_len", cfg.bean_length);
                if cane_length < 1.0 {
                    continue;
                }
                let cane_angle = (cell_rand.gen_unit("cane_angle") * 2.0 - 1.0) * cfg.bean_jitter * 0.5;
                let cane_dir = V2::new(cane_angle.sin(), -cane_angle.cos());
                let cane_segments = (cane_length / cfg.segment_len.max(0.5)).round().max(1.0);
                let cane_segment_len = cane_length / cane_segments;
                out.stalks.push(FoliageStalk {
                    stalk: GrassStalk::create(&mut out.rope_world, root, cane_dir, cane_segments as usize, cane_segment_len),
                    kind: FoliageKind::BeanCane,
                });

                let vines = cell_rand.gen_args("bean_stalks", cfg.bean_stalks).round().max(1.0) as i32;
                for s in 0..vines {
                    let rand = cell_rand.subrand(("bean_stalk", s));
                    let across = if vines > 1 { s as f32 / (vines - 1) as f32 * 2.0 - 1.0 } else { 0.0 };
                    let angle = across * cfg.bean_spread + (rand.gen_unit("jitter") * 2.0 - 1.0) * cfg.bean_jitter;
                    let dir = V2::new(angle.sin(), -angle.cos());
                    let length = cane_length * (0.75 + rand.gen_unit("length") * 0.25);
                    let segments = (length / cfg.segment_len.max(0.5)).round().max(1.0);
                    let segment_len = length / segments;
                    let seed = (rand.gen_unit("seed") * 1000.0) as i32;
                    out.stalks.push(FoliageStalk {
                        stalk: GrassStalk::create(&mut out.rope_world, root, dir, segments as usize, segment_len),
                        kind: FoliageKind::BeanVine { seed },
                    });
                }
            }
            _ => {}
        }
    }
    out
}
