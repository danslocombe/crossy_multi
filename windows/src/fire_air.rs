// Fire biome air: a small fluid sim over each visible fire stage, sharing the solver/shaders in air_field.rs with
// road air (road_air.rs). Each contiguous BlockStage run gets a grid the width of the screen covering its rows plus
// rows_above/rows_below rows of air, made when the stage comes on screen and dropped when it leaves.
//
// - Unbridged Lava cells emit smoke and heat each tick; bridged cells (a block landed on them) stop emitting.
// - Wind rolls through the band like the foliage breeze; hot air rises (buoyancy), swirls (vorticity), players
//   hopping through the band drag air and landing pushes it out.
// - Drawing: the smoke in solid bands before entities, and a heat shimmer over the fire stage rows (reusing
//   road_air.fs / heat_haze.fs).

use std::mem::MaybeUninit;

use crossy_multi_core::blocks::BlockMoveState;
use crossy_multi_core::map::{Map, RowType};
use crossy_multi_core::map::block_stage::BlockStageCell;
use crossy_multi_core::math::V2;
use crossy_multi_core::GameState;
use fields_iter::FieldsInspect;

use crate::air_field::{AirField, AirRenderer, AirStepConfig, FumesDrawConfig, HazeDrawConfig};
use crate::config_types::ConfigColor;
use crate::entities::{EntityContainer, FireMote};
use crate::player_local::PlayerLocal;

const LEVEL_BOTTOM_ROW: i32 = 20;

#[derive(Debug, Default, FieldsInspect)]
pub struct FireBiomeAirConfig {
    pub enabled: bool,

    pub cell_px: i32,
    pub rows_above: i32,
    pub rows_below: i32,
    pub pressure_iterations: i32,
    pub velocity_keep: f32,
    pub vorticity: f32,

    // Per unbridged fire cell per tick.
    pub fire_smoke: f32,
    pub fire_heat: f32,
    // Upward velocity added at the fire cells, and downward pull on cooled smoke (hot smoke is held up while
    // temperature * smoke_heat is near 1).
    pub fire_jet: f32,
    pub smoke_fall: f32,
    pub smoke_heat: f32,

    // Rolling wind (cells a tick), like the foliage breeze, plus ambient vertical turbulence for eddies.
    pub wind_amp: f32,
    pub wind_period: f32,
    pub wind_wavelength: f32,
    pub turbulence: f32,

    // Players: while hopping pull the air towards their velocity; landing pushes it out.
    pub player_radius: f32,
    pub player_drag: f32,
    pub land_push: f32,
    pub land_radius: f32,

    pub smoke_keep: f32,
    pub temperature_keep: f32,
    pub buoyancy: f32,

    pub smoke_band_1: f32,
    pub smoke_band_1_color: ConfigColor,
    pub smoke_band_1_opacity: f32,
    pub smoke_band_2: f32,
    pub smoke_band_2_color: ConfigColor,
    pub smoke_band_2_opacity: f32,
    pub smoke_band_3: f32,
    pub smoke_band_3_color: ConfigColor,
    pub smoke_band_3_opacity: f32,

    pub shift_px: f32,
    pub wave_freq: f32,
    pub wave_speed: f32,
    pub debug_view: bool,
}

pub static mut g_fire_biome_air_config: MaybeUninit<FireBiomeAirConfig> = MaybeUninit::uninit();

pub fn fire_biome_air_config() -> &'static FireBiomeAirConfig {
    unsafe { g_fire_biome_air_config.assume_init_ref() }
}

// Whether a block has been bridged at tile (x, y).
pub fn is_bridged(state: &GameState, x: i32, y: i32) -> bool {
    for region in state.blocks.regions.iter() {
        let Some(region) = region else {
            continue;
        };
        for slot in 0..region.block_count as usize {
            let block = region.blocks[slot];
            if block.pos.x == x && block.pos.y == y && block.move_state == BlockMoveState::Bridge {
                return true;
            }
        }
    }
    false
}


// Sample one bilinear field value at world pixel (x, y) in a grid of cell size `cell` and grid top `grid_top`.
fn sample_world(field: &[f32], w: usize, h: usize, grid_top: f32, cell: f32, x: f32, y: f32) -> f32 {
    let gx = (x / cell - 0.5).clamp(0.0, (w - 1) as f32);
    let gy = ((y - grid_top) / cell - 0.5).clamp(0.0, (h - 1) as f32);
    let x0 = gx.floor() as usize;
    let y0 = gy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = gx - x0 as f32;
    let fy = gy - y0 as f32;
    let a = field[y0 * w + x0] * (1.0 - fx) + field[y0 * w + x1] * fx;
    let b = field[y1 * w + x0] * (1.0 - fx) + field[y1 * w + x1] * fx;
    a * (1.0 - fy) + b * fy
}

struct FireAirBlock {
    top_row: i32,
    stage_rows: i32,
    hazed_rows: Vec<bool>,
    field: AirField,
}

impl FireAirBlock {
    fn new(map: &Map, round_id: u8, top_row: i32, stage_rows: i32) -> Self {
        let cfg = fire_biome_air_config();
        let cell_px = cfg.cell_px.clamp(1, 4);
        let first_row = top_row - cfg.rows_above.max(0);
        let rows = stage_rows + cfg.rows_above.max(0) + cfg.rows_below.max(0);

        let mut hazed_rows = Vec::with_capacity(rows as usize);
        for r in 0..rows {
            let row = first_row + r;
            let ground = row < LEVEL_BOTTOM_ROW && !crate::reflection::is_water(&map.get_row(round_id, row).row_type);
            hazed_rows.push(ground);
        }

        Self {
            top_row,
            stage_rows,
            hazed_rows,
            field: AirField::new((first_row * 8) as f32, rows, cell_px),
        }
    }
}

struct SeenPlayer {
    entity_id: i32,
    moving: bool,
    pos: V2,
}

pub struct FireBiomeAir {
    renderer: AirRenderer,
}

pub struct FireBiomeAirState {
    cell_px: i32,
    rows_margin: (i32, i32),
    blocks: Vec<FireAirBlock>,
    seen_players: Vec<SeenPlayer>,
    t: i32,
}

impl FireBiomeAir {
    pub fn load() -> Self {
        Self {
            renderer: AirRenderer::load("fire_smoke.fs"),
        }
    }

    pub fn ground_target(&self) -> raylib_sys::RenderTexture2D {
        self.renderer.ground_target()
    }

    pub fn active(&self, state: &FireBiomeAirState) -> bool {
        fire_biome_air_config().enabled && !state.blocks.is_empty()
    }

    pub fn draw_haze(&self, state: &FireBiomeAirState, camera_target: V2, time: f32) {
        let cfg = fire_biome_air_config();
        if !self.active(state) {
            return;
        }
        let haze_cfg = HazeDrawConfig {
            shift_px: cfg.shift_px,
            wave_freq: cfg.wave_freq,
            wave_speed: cfg.wave_speed,
            debug_view: cfg.debug_view,
        };
        for block in state.blocks.iter() {
            self.renderer.draw_haze(&block.field, &block.hazed_rows, &haze_cfg, camera_target, time);
        }
    }

    pub fn draw_fumes(&self, state: &FireBiomeAirState, camera_target: V2) {
        let cfg = fire_biome_air_config();
        if !self.active(state) {
            return;
        }
        let fumes_cfg = FumesDrawConfig {
            bands: [cfg.smoke_band_1, cfg.smoke_band_2, cfg.smoke_band_3],
            colors: [
                crate::sprites::with_opacity(*cfg.smoke_band_1_color, cfg.smoke_band_1_opacity),
                crate::sprites::with_opacity(*cfg.smoke_band_2_color, cfg.smoke_band_2_opacity),
                crate::sprites::with_opacity(*cfg.smoke_band_3_color, cfg.smoke_band_3_opacity),
            ],
            debug_view: cfg.debug_view,
        };
        for block in state.blocks.iter() {
            self.renderer.draw_fumes(&block.field, &fumes_cfg, camera_target);
        }
    }
}

impl FireBiomeAirState {
    pub fn new() -> Self {
        Self {
            cell_px: 0,
            rows_margin: (0, 0),
            blocks: Vec::new(),
            seen_players: Vec::new(),
            t: 0,
        }
    }

    pub fn tick(&mut self, map: &Map, view: &GameState, screen_y: i32, players: &[PlayerLocal]) {
        let cfg = fire_biome_air_config();
        let margin = (cfg.rows_above, cfg.rows_below);
        if cfg.cell_px != self.cell_px || margin != self.rows_margin || !cfg.enabled {
            self.cell_px = cfg.cell_px;
            self.rows_margin = margin;
            self.blocks.clear();
            self.seen_players.clear();
        }
        if !cfg.enabled {
            return;
        }
        self.t += 1;

        let round_id = view.get_round_id();
        self.find_stages(map, round_id, screen_y);
        self.add_players(players);
        for block in self.blocks.iter_mut() {
            Self::add_fire_sources(block, map, view, round_id);
            Self::add_wind(block, cfg, self.t);
            Self::add_smoke_fall(block, cfg);
            block.field.step(&AirStepConfig {
                buoyancy: cfg.buoyancy,
                vorticity: cfg.vorticity,
                pressure_iterations: cfg.pressure_iterations,
                velocity_keep: cfg.velocity_keep,
                scalar_keep: cfg.smoke_keep,
                temperature_keep: cfg.temperature_keep,
            });
        }
    }

    // Tracer motes (smoke/soot/embers) are carried by the same air velocity as the smoke field.
    pub fn advect_motes(&self, motes: &mut EntityContainer<FireMote>) {
        for mote in motes.inner.iter_mut() {
            for block in self.blocks.iter() {
                let field = &block.field;
                if !field.contains_y(mote.pos.y) {
                    continue;
                }
                let u = sample_world(&field.u, field.w, field.h, field.grid_top, field.cell, mote.pos.x, mote.pos.y);
                let v = sample_world(&field.v, field.w, field.h, field.grid_top, field.cell, mote.pos.x, mote.pos.y);
                mote.pos.x += u * field.cell;
                mote.pos.y += v * field.cell;
                break;
            }
        }
    }

    fn find_stages(&mut self, map: &Map, round_id: u8, screen_y: i32) {
        let mut stages: Vec<(i32, i32)> = Vec::new();
        let last = (screen_y + 21).min(LEVEL_BOTTOM_ROW - 1);
        let mut y = screen_y - 1;
        while y <= last {
            if !matches!(map.get_row(round_id, y).row_type, RowType::BlockStage(_)) {
                y += 1;
                continue;
            }
            let mut top = y;
            while matches!(map.get_row(round_id, top - 1).row_type, RowType::BlockStage(_)) {
                top -= 1;
            }
            let mut bottom = y;
            while bottom + 1 < LEVEL_BOTTOM_ROW && matches!(map.get_row(round_id, bottom + 1).row_type, RowType::BlockStage(_)) {
                bottom += 1;
            }
            stages.push((top, bottom - top + 1));
            y = bottom + 1;
        }

        let mut kept = Vec::with_capacity(self.blocks.len());
        for block in self.blocks.drain(..) {
            let mut still = false;
            for stage in stages.iter() {
                if stage.0 == block.top_row && stage.1 == block.stage_rows {
                    still = true;
                }
            }
            if still {
                kept.push(block);
            }
        }
        self.blocks = kept;

        for stage in stages.iter() {
            let mut have = false;
            for block in self.blocks.iter() {
                if block.top_row == stage.0 {
                    have = true;
                }
            }
            if !have {
                self.blocks.push(FireAirBlock::new(map, round_id, stage.0, stage.1));
            }
        }
    }

    fn add_fire_sources(block: &mut FireAirBlock, map: &Map, view: &GameState, round_id: u8) {
        let cfg = fire_biome_air_config();
        for row in block.top_row..block.top_row + block.stage_rows {
            if let RowType::BlockStage(descr) = &map.get_row(round_id, row).row_type {
                for x in 0..20 {
                    if descr.cells.cell(x) != BlockStageCell::Lava || is_bridged(view, x, row) {
                        continue;
                    }
                    block.field.add(
                        x as f32 * 8.0,
                        row as f32 * 8.0,
                        (x + 1) as f32 * 8.0,
                        (row + 1) as f32 * 8.0,
                        cfg.fire_smoke,
                        cfg.fire_heat,
                        0.0,
                    );
                    block.field.add_v(
                        x as f32 * 8.0,
                        row as f32 * 8.0,
                        (x + 1) as f32 * 8.0,
                        (row + 1) as f32 * 8.0,
                        -cfg.fire_jet,
                    );
                }
            }
        }
    }

    // Cooled smoke is heavier than warm smoke: once its heat has faded it sinks back, while hot smoke rises.
    fn add_smoke_fall(block: &mut FireAirBlock, cfg: &FireBiomeAirConfig) {
        for i in 0..block.field.scalar.len() {
            let heat = (block.field.temperature[i] * cfg.smoke_heat).clamp(0.0, 1.0);
            let heavy = block.field.scalar[i].clamp(0.0, 1.0) * (1.0 - heat);
            block.field.v[i] += cfg.smoke_fall * heavy;
        }
    }

    fn add_wind(block: &mut FireAirBlock, cfg: &FireBiomeAirConfig, t: i32) {
        if cfg.wind_amp == 0.0 {
            return;
        }
        let period_phase = if cfg.wind_period > 0.0 { t as f32 / cfg.wind_period * std::f32::consts::TAU } else { 0.0 };
        let k = if cfg.wind_wavelength > 0.0 { std::f32::consts::TAU / cfg.wind_wavelength } else { 0.0 };
        for cy in 0..block.field.h {
            let world_y = block.field.grid_top + (cy as f32 + 0.5) * block.field.cell;
            let wind = (period_phase - world_y * k).sin() * cfg.wind_amp;
            for cx in 0..block.field.w {
                let world_x = (cx as f32 + 0.5) * block.field.cell;
                let i = cy * block.field.w + cx;
                block.field.u[i] += wind + (period_phase * 1.1 - world_y * k * 1.3 + world_x * 0.23).sin() * cfg.turbulence * 0.5;
                block.field.v[i] += (period_phase * 1.6 + world_y * k * 0.7 + world_x * 0.17).sin() * cfg.turbulence;
            }
        }
    }

    fn add_players(&mut self, players: &[PlayerLocal]) {
        let cfg = fire_biome_air_config();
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
            let moved = (player.pos - prev_pos) * 8.0;
            if moved.mag() > 4.0 {
                continue;
            }
            let p = player.pos * 8.0;
            let feet = p + V2::new(4.0, 6.0);
            for block in self.blocks.iter_mut() {
                if !block.field.contains_y(feet.y) {
                    continue;
                }
                if player.moving {
                    let center = p + V2::new(4.0, 4.0);
                    block.field.drag_round(center, cfg.player_radius, moved.x / block.field.cell, moved.y / block.field.cell, cfg.player_drag.clamp(0.0, 1.0));
                }
                if was_moving && !player.moving {
                    block.field.push_out(feet, cfg.land_push / block.field.cell, cfg.land_radius);
                }
            }
        }
        self.seen_players = seen;
    }
}
