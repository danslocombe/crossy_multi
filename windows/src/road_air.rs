// Road air: a small fluid sim over each road, so the air above the tarmac visibly moves (the solver, field textures
// and shaders live in air_field.rs and are shared with fire biome air in fire_air.rs). Each road (its lanes both
// ways) gets a grid the width of the screen covering its rows plus a margin of air above and below, a few game
// pixels per cell, made when the road comes on screen and dropped when it leaves. Each tick (stable fluids, Stam):
// sources, buoyancy, swirl (vorticity confinement), advect velocity, make it divergence free (pressure), then
// advect the fumes and the temperature.
//
// - Cars are moving solid bodies: the cells under one take its velocity, so the air ahead is shoved and an eddying
//   wake forms behind. Moving cars blow exhaust out of the back (fumes, heat and a jet).
// - Players are bodies too while they hop, and landing blows a ring outward.
// - Temperature: cars and their exhaust heat the air, the road warms it a little; hot air rises (buoyancy) and
//   cools. It drives the heat shimmer.
//
// Drawing: the fumes in solid bands over the road, under the cars and players (so they stay crisp); the
// shimmer bends the ground over the roads by the temperature (resources/shaders/heat_haze.fs, the ground from
// Client::draw_heat_prepass). Drives off tick state only: captures are the same at any tick rate, and drawing
// changes nothing.

use std::mem::MaybeUninit;

use crossy_multi_core::{map::{Map, RowType}, math::V2};
use fields_iter::FieldsInspect;

use crate::config_types::ConfigColor;
use crate::entities::Car;
use crate::player_local::PlayerLocal;
use crate::air_field::{AirField, AirRenderer, AirStepConfig, FumesDrawConfig, HazeDrawConfig};

#[derive(Debug, Default, FieldsInspect)]
pub struct RoadAirConfig {
    pub enabled: bool,

    // The grid: cell_px game pixels per cell (1 to 4), covering each road plus rows_above and rows_below rows of air.
    pub cell_px: i32,
    pub rows_above: i32,
    pub rows_below: i32,
    // Solver: pressure passes per tick (more is less squashy), velocity kept per tick, swirl strength.
    pub pressure_iterations: i32,
    pub velocity_keep: f32,
    pub vorticity: f32,

    // Cars: how much the cells under a car take its velocity (1 solid, 0 not there), and the heat they add a tick.
    pub car_drag: f32,
    pub car_heat: f32,
    // Exhaust, behind a moving car over exhaust_px pixels (fading): fumes and heat added a tick, and a jet out of the
    // back (cells a tick).
    pub exhaust_px: f32,
    pub exhaust_fumes: f32,
    pub exhaust_heat: f32,
    pub exhaust_speed: f32,
    // Players: while hopping, the air within player_radius pixels of them is pulled towards their velocity by
    // player_drag (at their centre, fading to nothing at the edge), so they push a region of air the way they go;
    // landing pushes the air out by land_push (cells a tick) within land_radius pixels.
    pub player_radius: f32,
    pub player_drag: f32,
    pub land_push: f32,
    pub land_radius: f32,

    // Kept per tick; the road warms its rows by road_heat a tick; hot air rises at buoyancy cells a tick per unit.
    pub fumes_keep: f32,
    pub temperature_keep: f32,
    pub road_heat: f32,
    pub buoyancy: f32,

    // Fumes draw in solid bands, thin to dense: density from fumes_band_N draws fumes_band_N_color at
    // fumes_band_N_opacity (the highest band reached wins).
    pub fumes_band_1: f32,
    pub fumes_band_1_color: ConfigColor,
    pub fumes_band_1_opacity: f32,
    pub fumes_band_2: f32,
    pub fumes_band_2_color: ConfigColor,
    pub fumes_band_2_opacity: f32,
    pub fumes_band_3: f32,
    pub fumes_band_3_color: ConfigColor,
    pub fumes_band_3_opacity: f32,

    // The shimmer: pixels of sideways shift per unit of temperature, along a wave (radians per pixel down the
    // screen, radians per tick, moving upward).
    pub shift_px: f32,
    pub wave_freq: f32,
    pub wave_speed: f32,

    // Shows the temperature (red) and fumes (blue) instead.
    pub debug_view: bool,
}

pub static mut g_road_air_config: MaybeUninit<RoadAirConfig> = MaybeUninit::uninit();

pub fn road_air_config() -> &'static RoadAirConfig {
    unsafe { g_road_air_config.assume_init_ref() }
}

// The bottom of the level: rows from here down are never road (and the map must not be asked for them).
const LEVEL_BOTTOM_ROW: i32 = 20;

// One road's air.
struct AirBlock {
    // The road: its first row and how many.
    top_row: i32,
    road_rows: i32,
    hazed_rows: Vec<bool>,
    field: AirField,
}

impl AirBlock {
    fn new(map: &Map, round_id: u8, top_row: i32, road_rows: i32) -> Self {
        let cfg = road_air_config();
        let cell_px = cfg.cell_px.clamp(1, 4);
        let first_row = top_row - cfg.rows_above.max(0);
        let rows = road_rows + cfg.rows_above.max(0) + cfg.rows_below.max(0);

        let mut hazed_rows = Vec::with_capacity(rows as usize);
        for r in 0..rows {
            let row = first_row + r;
            let ground = row < LEVEL_BOTTOM_ROW && !crate::reflection::is_water(&map.get_row(round_id, row).row_type);
            hazed_rows.push(ground);
        }

        Self {
            top_row,
            road_rows,
            hazed_rows,
            field: AirField::new((first_row * 8) as f32, rows, cell_px),
        }
    }

    fn contains_y(&self, y: f32) -> bool {
        self.field.contains_y(y)
    }

    fn drag(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, u: f32, v: f32, drag: f32) {
        self.field.drag(x0, y0, x1, y1, u, v, drag);
    }

    fn add(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, fumes: f32, heat: f32, u: f32) {
        self.field.add(x0, y0, x1, y1, fumes, heat, u);
    }

    fn drag_round(&mut self, center: V2, radius: f32, u: f32, v: f32, drag: f32) {
        self.field.drag_round(center, radius, u, v, drag);
    }

    fn push_out(&mut self, center: V2, push: f32, radius: f32) {
        self.field.push_out(center, push, radius);
    }

    fn step(&mut self) {
        let cfg = road_air_config();
        let field = &mut self.field;

        // The road warms the air over it.
        let road_y0 = (((self.top_row * 8) as f32 - field.grid_top) / field.cell) as usize;
        let road_y1 = (road_y0 + (self.road_rows * 8) as usize / field.cell as usize).min(field.h);
        for cy in road_y0..road_y1 {
            for cx in 0..field.w {
                field.temperature[cy * field.w + cx] += cfg.road_heat;
            }
        }

        field.step(&AirStepConfig {
            buoyancy: cfg.buoyancy,
            vorticity: cfg.vorticity,
            pressure_iterations: cfg.pressure_iterations,
            velocity_keep: cfg.velocity_keep,
            scalar_keep: cfg.fumes_keep,
            temperature_keep: cfg.temperature_keep,
        });
    }
}

// A player as the air saw them last tick.
struct SeenPlayer {
    entity_id: i32,
    moving: bool,
    pos: V2,
}

pub struct RoadAir {
    renderer: AirRenderer,
}

// Per-scene road-air state (owned by the client's scene world).
pub struct RoadAirState {
    cell_px: i32,
    rows_margin: (i32, i32),
    blocks: Vec<AirBlock>,
    // Last tick's car positions, in the map's order, to tell how far each moved.
    prev_cars: Vec<V2>,
    seen_players: Vec<SeenPlayer>,
}

impl RoadAir {
    pub fn load() -> Self {
        Self {
            renderer: AirRenderer::load("road_air.fs"),
        }
    }
}

impl RoadAirState {
    pub fn new() -> Self {
        Self {
            cell_px: 0,
            rows_margin: (0, 0),
            blocks: Vec::new(),
            prev_cars: Vec::new(),
            seen_players: Vec::new(),
        }
    }

    // Once per tick after the players, cars and camera. screen_y is the top row on screen.
    pub fn tick(&mut self, map: &Map, round_id: u8, screen_y: i32, cars: &[Car], players: &[PlayerLocal]) {
        let cfg = road_air_config();

        // A change to the grid's shape starts the air again.
        let margin = (cfg.rows_above, cfg.rows_below);
        if cfg.cell_px != self.cell_px || margin != self.rows_margin || !cfg.enabled {
            self.cell_px = cfg.cell_px;
            self.rows_margin = margin;
            self.blocks.clear();
            self.prev_cars.clear();
        }
        if !cfg.enabled {
            self.seen_players.clear();
            return;
        }

        self.find_roads(map, round_id, screen_y);
        self.add_cars(cars);
        self.add_players(players);
        for block in self.blocks.iter_mut() {
            block.step();
        }
    }

    // Makes a block for each road on screen that hasn't one, and drops those for roads that have left.
    fn find_roads(&mut self, map: &Map, round_id: u8, screen_y: i32) {
        let mut roads: Vec<(i32, i32)> = Vec::new();
        let last = (screen_y + 21).min(LEVEL_BOTTOM_ROW - 1);
        let mut y = screen_y - 1;
        while y <= last {
            if !matches!(map.get_row(round_id, y).row_type, RowType::Road(_)) {
                y += 1;
                continue;
            }
            // The road's whole extent, past the screen's top if it carries on up there.
            let mut top = y;
            while matches!(map.get_row(round_id, top - 1).row_type, RowType::Road(_)) {
                top -= 1;
            }
            let mut bottom = y;
            while bottom + 1 < LEVEL_BOTTOM_ROW && matches!(map.get_row(round_id, bottom + 1).row_type, RowType::Road(_)) {
                bottom += 1;
            }
            roads.push((top, bottom - top + 1));
            y = bottom + 1;
        }

        let mut kept = Vec::with_capacity(roads.len());
        for block in self.blocks.drain(..) {
            let mut still = false;
            for road in roads.iter() {
                if road.0 == block.top_row && road.1 == block.road_rows {
                    still = true;
                }
            }
            if still {
                kept.push(block);
            }
        }
        self.blocks = kept;

        for road in roads.iter() {
            let mut have = false;
            for block in self.blocks.iter() {
                if block.top_row == road.0 {
                    have = true;
                }
            }
            if !have {
                self.blocks.push(AirBlock::new(map, round_id, road.0, road.1));
            }
        }
    }

    // Cars as moving bodies, heating the air, and their exhaust.
    fn add_cars(&mut self, cars: &[Car]) {
        let cfg = road_air_config();
        for (i, car) in cars.iter().enumerate() {
            // How far it moved since last tick, matched by order; one that jumped (wrapped round, or the list
            // changed) counts as still.
            let mut dx = 0.0;
            if let Some(prev) = self.prev_cars.get(i) {
                if prev.y == car.pos.y && (car.pos.x - prev.x).abs() < 8.0 {
                    dx = car.pos.x - prev.x;
                }
            }
            // The body: the lower part of the sprite, about 20 by 8 pixels round its position.
            let (x0, x1) = (car.pos.x - 10.0, car.pos.x + 10.0);
            let (y0, y1) = (car.pos.y - 2.0, car.pos.y + 6.0);
            for block in self.blocks.iter_mut() {
                if !block.contains_y(car.pos.y) {
                    continue;
                }
                let cell_u = dx / block.field.cell;
                block.drag(x0, y0, x1, y1, cell_u, 0.0, cfg.car_drag.clamp(0.0, 1.0));
                block.add(x0, y0, x1, y1, 0.0, cfg.car_heat, 0.0);

                if dx != 0.0 && cfg.exhaust_px > 0.0 {
                    let back = -dx.signum();
                    let len = cfg.exhaust_px.ceil() as i32;
                    let edge = if back < 0.0 { x0 } else { x1 };
                    for k in 0..len {
                        let fade = 1.0 - k as f32 / len as f32;
                        let x = edge + back * k as f32;
                        block.add(x - 0.5, y0 + 4.0, x + 0.5, y1, cfg.exhaust_fumes * fade, cfg.exhaust_heat * fade, back * cfg.exhaust_speed * fade);
                    }
                }
            }
        }
        self.prev_cars.clear();
        for car in cars.iter() {
            self.prev_cars.push(car.pos);
        }
    }

    // Players as bodies while they hop, and a puff out where they land.
    fn add_players(&mut self, players: &[PlayerLocal]) {
        let cfg = road_air_config();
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
            // More than a hop in a tick is a teleport, not a move.
            if moved.mag() > 4.0 {
                continue;
            }
            let p = player.pos * 8.0;
            let feet = p + V2::new(4.0, 6.0);
            for block in self.blocks.iter_mut() {
                if !block.contains_y(feet.y) {
                    continue;
                }
                if player.moving {
                    let center = p + V2::new(4.0, 4.0);
                    block.drag_round(center, cfg.player_radius, moved.x / block.field.cell, moved.y / block.field.cell, cfg.player_drag.clamp(0.0, 1.0));
                }
                if was_moving && !player.moving {
                    block.push_out(feet, cfg.land_push / block.field.cell, cfg.land_radius);
                }
            }
        }
        self.seen_players = seen;
    }

}

impl RoadAir {
    // Where Client::draw_heat_prepass draws the ground the shimmer bends.
    pub fn ground_target(&self) -> raylib_sys::RenderTexture2D {
        self.renderer.ground_target()
    }

    // Whether there's a road's air on screen to draw.
    pub fn active(&self, state: &RoadAirState) -> bool {
        road_air_config().enabled && !state.blocks.is_empty()
    }

    // The ground over each road and its air, bent by the temperature. Inside the main pass's BeginMode2D, straight
    // after the ground (before the water, which it mustn't draw over). camera_target is that camera's target; time
    // is VisualEffects::t.
    pub fn draw_haze(&self, state: &RoadAirState, camera_target: V2, time: f32) {
        let cfg = road_air_config();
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

    // The fumes over the roads, before the entities (cars and players draw on top). Inside the main pass's BeginMode2D.
    pub fn draw_fumes(&self, state: &RoadAirState, camera_target: V2) {
        let cfg = road_air_config();
        if !self.active(state) {
            return;
        }
        let fumes_cfg = FumesDrawConfig {
            bands: [cfg.fumes_band_1, cfg.fumes_band_2, cfg.fumes_band_3],
            colors: [
                crate::sprites::with_opacity(*cfg.fumes_band_1_color, cfg.fumes_band_1_opacity),
                crate::sprites::with_opacity(*cfg.fumes_band_2_color, cfg.fumes_band_2_opacity),
                crate::sprites::with_opacity(*cfg.fumes_band_3_color, cfg.fumes_band_3_opacity),
            ],
            debug_view: cfg.debug_view,
        };
        for block in state.blocks.iter() {
            self.renderer.draw_fumes(&block.field, &fumes_cfg, camera_target);
        }
    }
}

