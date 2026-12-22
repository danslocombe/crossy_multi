// Road air: a small fluid sim over each road, so the air above the tarmac visibly moves. Each road (its lanes both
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

use crate::{c_str_leaky, config_types::ConfigColor, entities::Car, player_local::PlayerLocal};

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
    // The grid: its top in world pixels, size in cells, pixels per cell.
    grid_top: f32,
    w: usize,
    h: usize,
    cell: f32,
    // Per cell. Velocity in cells a tick.
    u: Vec<f32>,
    v: Vec<f32>,
    fumes: Vec<f32>,
    temperature: Vec<f32>,
    // Pressure, kept from tick to tick so each tick's passes start close to the answer.
    pressure: Vec<f32>,
    // Scratch, reused every step instead of allocated: a copy of a field being advected, the divergence, the next
    // pressure pass, the curl.
    scratch_a: Vec<f32>,
    scratch_b: Vec<f32>,
    divergence: Vec<f32>,
    pressure_next: Vec<f32>,
    curl: Vec<f32>,
    // Per 8 pixel row of the grid: does the shimmer bend it (ground: not water, and in the level).
    hazed_rows: Vec<bool>,
    fumes_texture: raylib_sys::Texture2D,
    temperature_texture: raylib_sys::Texture2D,
}

impl Drop for AirBlock {
    fn drop(&mut self) {
        unsafe {
            raylib_sys::UnloadTexture(self.fumes_texture);
            raylib_sys::UnloadTexture(self.temperature_texture);
        }
    }
}

fn load_field_texture(w: usize, h: usize) -> raylib_sys::Texture2D {
    let mut zeros = vec![0.0f32; w * h];
    let image = raylib_sys::Image {
        data: zeros.as_mut_ptr() as *mut std::ffi::c_void,
        width: w as i32,
        height: h as i32,
        mipmaps: 1,
        format: raylib_sys::PixelFormat::PIXELFORMAT_UNCOMPRESSED_R32 as i32,
    };
    unsafe {
        // LoadTextureFromImage copies the pixels, so the image can point at the Vec.
        let texture = raylib_sys::LoadTextureFromImage(image);
        // Read smoothly between cells.
        raylib_sys::SetTextureFilter(texture, raylib_sys::TextureFilter::TEXTURE_FILTER_BILINEAR as i32);
        texture
    }
}

impl AirBlock {
    fn new(map: &Map, round_id: u8, top_row: i32, road_rows: i32) -> Self {
        let cfg = road_air_config();
        let cell_px = cfg.cell_px.clamp(1, 4);
        let first_row = top_row - cfg.rows_above.max(0);
        let rows = road_rows + cfg.rows_above.max(0) + cfg.rows_below.max(0);
        let w = (160 / cell_px) as usize;
        let h = (rows * 8 / cell_px) as usize;

        let mut hazed_rows = Vec::with_capacity(rows as usize);
        for r in 0..rows {
            let row = first_row + r;
            let ground = row < LEVEL_BOTTOM_ROW && !crate::reflection::is_water(&map.get_row(round_id, row).row_type);
            hazed_rows.push(ground);
        }

        Self {
            top_row,
            road_rows,
            grid_top: (first_row * 8) as f32,
            w,
            h,
            cell: cell_px as f32,
            u: vec![0.0; w * h],
            v: vec![0.0; w * h],
            fumes: vec![0.0; w * h],
            temperature: vec![0.0; w * h],
            pressure: vec![0.0; w * h],
            scratch_a: vec![0.0; w * h],
            scratch_b: vec![0.0; w * h],
            divergence: vec![0.0; w * h],
            pressure_next: vec![0.0; w * h],
            curl: vec![0.0; w * h],
            hazed_rows,
            fumes_texture: load_field_texture(w, h),
            temperature_texture: load_field_texture(w, h),
        }
    }

    // The cells whose centres are in the world rectangle (x0, y0) to (x1, y1), as (x range, y range).
    fn cells_in(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let cx0 = ((x0 / self.cell) - 0.5).ceil().max(0.0) as usize;
        let cx1 = (((x1 / self.cell) - 0.5).floor() + 1.0).clamp(0.0, self.w as f32) as usize;
        let cy0 = (((y0 - self.grid_top) / self.cell) - 0.5).ceil().max(0.0) as usize;
        let cy1 = ((((y1 - self.grid_top) / self.cell) - 0.5).floor() + 1.0).clamp(0.0, self.h as f32) as usize;
        (cx0..cx1.max(cx0), cy0..cy1.max(cy0))
    }

    // Cells under a moving body take its velocity (u, v, cells a tick) by drag.
    fn drag(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, u: f32, v: f32, drag: f32) {
        let (xs, ys) = self.cells_in(x0, y0, x1, y1);
        for cy in ys {
            for cx in xs.clone() {
                let i = cy * self.w + cx;
                self.u[i] += (u - self.u[i]) * drag;
                self.v[i] += (v - self.v[i]) * drag;
            }
        }
    }

    fn add(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, fumes: f32, heat: f32, u: f32) {
        let (xs, ys) = self.cells_in(x0, y0, x1, y1);
        for cy in ys {
            for cx in xs.clone() {
                let i = cy * self.w + cx;
                self.fumes[i] += fumes;
                self.temperature[i] += heat;
                self.u[i] += u;
            }
        }
    }

    // Pulls the air within radius pixels of a world point towards velocity (u, v, cells a tick) by drag at the centre,
    // fading to nothing at the edge.
    fn drag_round(&mut self, center: V2, radius: f32, u: f32, v: f32, drag: f32) {
        if radius <= 0.0 {
            return;
        }
        let (xs, ys) = self.cells_in(center.x - radius, center.y - radius, center.x + radius, center.y + radius);
        for cy in ys {
            for cx in xs.clone() {
                let p = V2::new((cx as f32 + 0.5) * self.cell, self.grid_top + (cy as f32 + 0.5) * self.cell);
                let d = p.dist(center);
                if d < radius {
                    let i = cy * self.w + cx;
                    let k = drag * (1.0 - d / radius);
                    self.u[i] += (u - self.u[i]) * k;
                    self.v[i] += (v - self.v[i]) * k;
                }
            }
        }
    }

    // Pushes the air out from a world point, falling off to nothing at radius pixels.
    fn push_out(&mut self, center: V2, push: f32, radius: f32) {
        if radius <= 0.0 {
            return;
        }
        let (xs, ys) = self.cells_in(center.x - radius, center.y - radius, center.x + radius, center.y + radius);
        for cy in ys {
            for cx in xs.clone() {
                let p = V2::new((cx as f32 + 0.5) * self.cell, self.grid_top + (cy as f32 + 0.5) * self.cell);
                let away = p - center;
                let d = away.mag();
                if d > 0.01 && d < radius {
                    let i = cy * self.w + cx;
                    let f = away.norm() * (push * (1.0 - d / radius));
                    self.u[i] += f.x;
                    self.v[i] += f.y;
                }
            }
        }
    }

    // Whether a world y is in the grid.
    fn contains_y(&self, y: f32) -> bool {
        y >= self.grid_top && y < self.grid_top + self.h as f32 * self.cell
    }

    fn step(&mut self) {
        let cfg = road_air_config();
        let w = self.w;
        let h = self.h;

        // The road warms the air over it; hot air rises.
        let road_y0 = (((self.top_row * 8) as f32 - self.grid_top) / self.cell) as usize;
        let road_y1 = (road_y0 + (self.road_rows * 8) as usize / self.cell as usize).min(h);
        for cy in road_y0..road_y1 {
            for cx in 0..w {
                self.temperature[cy * w + cx] += cfg.road_heat;
            }
        }
        for i in 0..w * h {
            self.v[i] -= cfg.buoyancy * self.temperature[i];
        }

        if cfg.vorticity > 0.0 {
            self.confine_vorticity(cfg.vorticity);
        }

        // Advect velocity by itself (from copies, since it's read while it's written).
        self.scratch_a.copy_from_slice(&self.u);
        self.scratch_b.copy_from_slice(&self.v);
        advect(&mut self.u, &self.scratch_a, &self.scratch_a, &self.scratch_b, w, h);
        advect(&mut self.v, &self.scratch_b, &self.scratch_a, &self.scratch_b, w, h);

        self.project(cfg.pressure_iterations.clamp(0, 64) as usize);

        self.scratch_a.copy_from_slice(&self.fumes);
        advect(&mut self.fumes, &self.scratch_a, &self.u, &self.v, w, h);
        self.scratch_a.copy_from_slice(&self.temperature);
        advect(&mut self.temperature, &self.scratch_a, &self.u, &self.v, w, h);

        let velocity_keep = cfg.velocity_keep.clamp(0.0, 1.0);
        let fumes_keep = cfg.fumes_keep.clamp(0.0, 1.0);
        let temperature_keep = cfg.temperature_keep.clamp(0.0, 1.0);
        for i in 0..w * h {
            self.u[i] *= velocity_keep;
            self.v[i] *= velocity_keep;
            self.fumes[i] = (self.fumes[i] * fumes_keep).min(4.0);
            self.temperature[i] = (self.temperature[i] * temperature_keep).min(4.0);
        }
    }

    // Makes the velocity divergence free: the air doesn't bunch up or empty out, it goes round. The sides and top
    // are open (pressure 0 beyond them: air leaves the screen, and hot air rises out of the top); the bottom is a
    // wall.
    fn project(&mut self, iterations: usize) {
        let w = self.w;
        let h = self.h;
        let div = &mut self.divergence;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let ur = if x + 1 < w { self.u[i + 1] } else { self.u[i] };
                let ul = if x > 0 { self.u[i - 1] } else { self.u[i] };
                let vd = if y + 1 < h { self.v[i + w] } else { 0.0 };
                let vu = if y > 0 { self.v[i - w] } else { self.v[i] };
                div[i] = -0.5 * (ur - ul + vd - vu);
            }
        }

        // Starting from last tick's pressure.
        let p = &mut self.pressure;
        let next = &mut self.pressure_next;
        for _ in 0..iterations {
            for y in 0..h {
                for x in 0..w {
                    let i = y * w + x;
                    let pl = if x > 0 { p[i - 1] } else { 0.0 };
                    let pr = if x + 1 < w { p[i + 1] } else { 0.0 };
                    let pu = if y > 0 { p[i - w] } else { 0.0 };
                    let pd = if y + 1 < h { p[i + w] } else { p[i] };
                    next[i] = (div[i] + pl + pr + pu + pd) * 0.25;
                }
            }
            std::mem::swap(p, next);
        }
        let p = &self.pressure;

        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let pl = if x > 0 { p[i - 1] } else { 0.0 };
                let pr = if x + 1 < w { p[i + 1] } else { 0.0 };
                let pu = if y > 0 { p[i - w] } else { 0.0 };
                let pd = if y + 1 < h { p[i + w] } else { p[i] };
                self.u[i] -= 0.5 * (pr - pl);
                self.v[i] -= 0.5 * (pd - pu);
            }
        }
        for x in 0..w {
            self.v[(h - 1) * w + x] = self.v[(h - 1) * w + x].min(0.0);
        }
    }

    // Puts back the swirl that the coarse grid and advection smear out: a push round each eddy's centre.
    fn confine_vorticity(&mut self, strength: f32) {
        let w = self.w;
        let h = self.h;
        if w < 3 || h < 3 {
            return;
        }
        let curl = &mut self.curl;
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                curl[i] = 0.5 * ((self.v[i + 1] - self.v[i - 1]) - (self.u[i + w] - self.u[i - w]));
            }
        }
        for y in 2..h.saturating_sub(2) {
            for x in 2..w.saturating_sub(2) {
                let i = y * w + x;
                let nx = 0.5 * (curl[i + 1].abs() - curl[i - 1].abs());
                let ny = 0.5 * (curl[i + w].abs() - curl[i - w].abs());
                let len = (nx * nx + ny * ny).sqrt() + 1e-5;
                let (nx, ny) = (nx / len, ny / len);
                self.u[i] += strength * ny * curl[i];
                self.v[i] -= strength * nx * curl[i];
            }
        }
    }

    fn upload(&self) {
        unsafe {
            raylib_sys::UpdateTexture(self.fumes_texture, self.fumes.as_ptr().cast());
            raylib_sys::UpdateTexture(self.temperature_texture, self.temperature.as_ptr().cast());
        }
    }
}

// field carried along by the velocity (u, v), into out: each cell takes what was one tick upstream
// (semi-Lagrangian).
fn advect(out: &mut [f32], field: &[f32], u: &[f32], v: &[f32], w: usize, h: usize) {
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let sx = x as f32 - u[i];
            let sy = y as f32 - v[i];
            out[i] = sample(field, w, h, sx, sy);
        }
    }
}

// Bilinear, clamped to the grid.
fn sample(field: &[f32], w: usize, h: usize, x: f32, y: f32) -> f32 {
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let a = field[y0 * w + x0] * (1.0 - fx) + field[y0 * w + x1] * fx;
    let b = field[y1 * w + x0] * (1.0 - fx) + field[y1 * w + x1] * fx;
    a * (1.0 - fy) + b * fy
}

// A player as the air saw them last tick.
struct SeenPlayer {
    entity_id: i32,
    moving: bool,
    pos: V2,
}

pub struct RoadAir {
    fumes_shader: FumesShader,
    haze_shader: HazeShader,
    // The ground the shimmer bends, drawn by Client::draw_heat_prepass. Framebuffer sized.
    ground: raylib_sys::RenderTexture2D,
}

// Per-scene road-air state (owned by the client's scene world).
pub struct RoadAirState {
    round_id: u8,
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
            fumes_shader: FumesShader::load(),
            haze_shader: HazeShader::load(),
            ground: unsafe { raylib_sys::LoadRenderTexture(160, 160) },
        }
    }
}

impl RoadAirState {
    pub fn new() -> Self {
        Self {
            round_id: u8::MAX,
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

        // A new round, or a change to the grid's shape, starts the air again.
        let margin = (cfg.rows_above, cfg.rows_below);
        if round_id != self.round_id || cfg.cell_px != self.cell_px || margin != self.rows_margin || !cfg.enabled {
            self.round_id = round_id;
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
                let cell_u = dx / block.cell;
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
                    block.drag_round(center, cfg.player_radius, moved.x / block.cell, moved.y / block.cell, cfg.player_drag.clamp(0.0, 1.0));
                }
                if was_moving && !player.moving {
                    block.push_out(feet, cfg.land_push / block.cell, cfg.land_radius);
                }
            }
        }
        self.seen_players = seen;
    }

}

impl RoadAir {
    // Where Client::draw_heat_prepass draws the ground the shimmer bends.
    pub fn ground_target(&self) -> raylib_sys::RenderTexture2D {
        self.ground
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
        for block in state.blocks.iter() {
            block.upload();
            let origin = V2::new(0.0, block.grid_top) - camera_target;
            self.haze_shader.begin(block, self.ground, origin, time, cfg);
            unsafe {
                raylib_sys::rlSetTexture(self.ground.texture.id);
                raylib_sys::rlBegin(raylib_sys::RL_QUADS as i32);
                for (r, hazed) in block.hazed_rows.iter().enumerate() {
                    if *hazed {
                        let y0 = block.grid_top + (r * 8) as f32;
                        quad(y0, y0 + 8.0);
                    }
                }
                raylib_sys::rlEnd();
                raylib_sys::rlSetTexture(0);
                raylib_sys::rlDrawRenderBatchActive();
                raylib_sys::EndShaderMode();
            }
        }
    }

    // The fumes over the roads, before the entities (cars and players draw on top). Inside the main pass's BeginMode2D.
    pub fn draw_fumes(&self, state: &RoadAirState, camera_target: V2) {
        let cfg = road_air_config();
        if !self.active(state) {
            return;
        }
        for block in state.blocks.iter() {
            let origin = V2::new(0.0, block.grid_top) - camera_target;
            self.fumes_shader.begin(block, origin, cfg);
            unsafe {
                raylib_sys::rlSetTexture(block.fumes_texture.id);
                raylib_sys::rlBegin(raylib_sys::RL_QUADS as i32);
                quad(block.grid_top, block.grid_top + block.h as f32 * block.cell);
                raylib_sys::rlEnd();
                raylib_sys::rlSetTexture(0);
                raylib_sys::rlDrawRenderBatchActive();
                raylib_sys::EndShaderMode();
            }
        }
    }
}

// A full-width quad from y0 to y1 (world pixels).
unsafe fn quad(y0: f32, y1: f32) { unsafe {
    raylib_sys::rlColor4ub(255, 255, 255, 255);
    raylib_sys::rlTexCoord2f(0.0, 0.0);
    raylib_sys::rlVertex2f(-64.0, y0);
    raylib_sys::rlTexCoord2f(0.0, 1.0);
    raylib_sys::rlVertex2f(-64.0, y1);
    raylib_sys::rlTexCoord2f(1.0, 1.0);
    raylib_sys::rlVertex2f(224.0, y1);
    raylib_sys::rlTexCoord2f(1.0, 0.0);
    raylib_sys::rlVertex2f(224.0, y0);
}}

struct HazeShader {
    shader: raylib_sys::Shader,
    loc_heat: i32,
    loc_ground: i32,
    loc_screen_size: i32,
    loc_heat_origin: i32,
    loc_heat_size: i32,
    loc_time: i32,
    loc_shift_px: i32,
    loc_wave_freq: i32,
    loc_wave_speed: i32,
    loc_world_top: i32,
    loc_debug_view: i32,
}

impl HazeShader {
    fn load() -> Self {
        let shader = load_shader("heat_haze.fs");
        Self {
            shader,
            loc_heat: location(shader, "heat"),
            loc_ground: location(shader, "ground"),
            loc_screen_size: location(shader, "screen_size"),
            loc_heat_origin: location(shader, "heat_origin"),
            loc_heat_size: location(shader, "heat_size"),
            loc_time: location(shader, "time"),
            loc_shift_px: location(shader, "shift_px"),
            loc_wave_freq: location(shader, "wave_freq"),
            loc_wave_speed: location(shader, "wave_speed"),
            loc_world_top: location(shader, "world_top"),
            loc_debug_view: location(shader, "debug_view"),
        }
    }

    fn begin(&self, block: &AirBlock, ground: raylib_sys::RenderTexture2D, origin: V2, time: f32, cfg: &RoadAirConfig) {
        unsafe {
            raylib_sys::BeginShaderMode(self.shader);
            // After BeginShaderMode: raylib forgets bound samplers whenever it flushes a batch.
            raylib_sys::SetShaderValueTexture(self.shader, self.loc_heat, block.temperature_texture);
            raylib_sys::SetShaderValueTexture(self.shader, self.loc_ground, ground.texture);
        }
        set_vec2(self.shader, self.loc_screen_size, 160.0, 160.0);
        set_vec2(self.shader, self.loc_heat_origin, origin.x, origin.y);
        set_vec2(self.shader, self.loc_heat_size, block.w as f32 * block.cell, block.h as f32 * block.cell);
        set_float(self.shader, self.loc_time, time);
        set_float(self.shader, self.loc_shift_px, cfg.shift_px);
        set_float(self.shader, self.loc_wave_freq, cfg.wave_freq);
        set_float(self.shader, self.loc_wave_speed, cfg.wave_speed);
        set_float(self.shader, self.loc_world_top, block.grid_top);
        set_int(self.shader, self.loc_debug_view, if cfg.debug_view { 1 } else { 0 });
    }
}

struct FumesShader {
    shader: raylib_sys::Shader,
    loc_fumes: i32,
    loc_temperature: i32,
    loc_screen_size: i32,
    loc_origin: i32,
    loc_size: i32,
    loc_bands: i32,
    loc_band_colors: i32,
    loc_debug_view: i32,
}

impl FumesShader {
    fn load() -> Self {
        let shader = load_shader("road_air.fs");
        Self {
            shader,
            loc_fumes: location(shader, "fumes"),
            loc_temperature: location(shader, "temperature"),
            loc_screen_size: location(shader, "screen_size"),
            loc_origin: location(shader, "origin"),
            loc_size: location(shader, "size"),
            loc_bands: location(shader, "bands"),
            loc_band_colors: location(shader, "band_colors"),
            loc_debug_view: location(shader, "debug_view"),
        }
    }

    fn begin(&self, block: &AirBlock, origin: V2, cfg: &RoadAirConfig) {
        unsafe {
            raylib_sys::BeginShaderMode(self.shader);
            raylib_sys::SetShaderValueTexture(self.shader, self.loc_fumes, block.fumes_texture);
            raylib_sys::SetShaderValueTexture(self.shader, self.loc_temperature, block.temperature_texture);
        }
        set_vec2(self.shader, self.loc_screen_size, 160.0, 160.0);
        set_vec2(self.shader, self.loc_origin, origin.x, origin.y);
        set_vec2(self.shader, self.loc_size, block.w as f32 * block.cell, block.h as f32 * block.cell);
        let bands = [cfg.fumes_band_1, cfg.fumes_band_2, cfg.fumes_band_3];
        let mut band_colors = [0.0f32; 12];
        let colors = [
            crate::sprites::with_opacity(*cfg.fumes_band_1_color, cfg.fumes_band_1_opacity),
            crate::sprites::with_opacity(*cfg.fumes_band_2_color, cfg.fumes_band_2_opacity),
            crate::sprites::with_opacity(*cfg.fumes_band_3_color, cfg.fumes_band_3_opacity),
        ];
        for (k, c) in colors.iter().enumerate() {
            band_colors[k * 4] = c.r as f32 / 255.0;
            band_colors[k * 4 + 1] = c.g as f32 / 255.0;
            band_colors[k * 4 + 2] = c.b as f32 / 255.0;
            band_colors[k * 4 + 3] = c.a as f32 / 255.0;
        }
        unsafe {
            raylib_sys::SetShaderValue(self.shader, self.loc_bands, bands.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC3 as i32);
            raylib_sys::SetShaderValueV(self.shader, self.loc_band_colors, band_colors.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC4 as i32, 3);
        }
        set_int(self.shader, self.loc_debug_view, if cfg.debug_view { 1 } else { 0 });
    }
}

fn load_shader(file: &str) -> raylib_sys::Shader {
    let path = format!("{}/shaders/{}", crate::resource_dir(), file);
    let shader = unsafe { raylib_sys::LoadShader(std::ptr::null(), c_str_leaky(&path)) };
    if shader.id == unsafe { raylib_sys::rlGetShaderIdDefault() } || shader.locs.is_null() {
        err!("Could not load shader {}", path);
    }
    shader
}

fn location(shader: raylib_sys::Shader, name: &str) -> i32 {
    let loc = unsafe { raylib_sys::GetShaderLocation(shader, c_str_leaky(name)) };
    if loc == -1 {
        err!("Could not find '{}' in a road air shader", name);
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

fn set_vec2(shader: raylib_sys::Shader, loc: i32, x: f32, y: f32) {
    let values = [x, y];
    unsafe {
        raylib_sys::SetShaderValue(shader, loc, values.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC2 as i32);
    }
}
