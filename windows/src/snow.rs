// Snow on the ice: drifted against the blocks and the ice's edges and thin in the open, so ice shows between the
// drifts (and reads as ice), with a stipple of missing pixels at the drifts' edges; players sweep it away where
// they go, revealing the ice (and its reflections) underneath. A row's drifts are worked out once, when it comes
// onto the grid: depth falls from full against anything that isn't ice to nothing drift_px away, plus smooth noise
// fixed to the world; below drift_threshold it's ice, then a stipple_band of thinning stipple, then snow. A grid of what each game pixel is (snow, swept ice, or a ridge of snow pushed aside)
// over the rows on screen, anchored to world rows like the water's grid, reset each round. Each tick, for each
// player on the ice, a capsule along the path their feet took since last tick (a hop between tiles, a slide across
// several) is cleared, its edge ragged by fixed per-pixel noise, and the snow just beside it becomes a ridge.
//
// Drawn after the ice and its reflections (snow is matte and covers them), before the entities, in one pass: the
// grid is uploaded as a one byte per pixel texture and resources/shaders/snow.fs colours each pixel (two soft tones
// by tile like the board's checker, a darker rim where snow meets swept ice, ridges). Stepped in Client::tick;
// drawing only reads.

use std::mem::MaybeUninit;

use crossy_multi_core::{map::{Map, RowType}, math::V2};
use fields_iter::FieldsInspect;

use crate::{c_str_leaky, config_types::ConfigColor, player_local::PlayerLocal};

#[derive(Debug, Default, FieldsInspect)]
pub struct SnowConfig {
    pub enabled: bool,

    // A player sweeps a path sweep_radius pixels either side of their feet (feet_y below the top of their tile),
    // its edge moved in or out by up to edge_noise_px per pixel; the snow within ridge_px beyond it is pushed into
    // a ridge.
    pub feet_y: f32,
    pub sweep_radius: f32,
    pub edge_noise_px: f32,
    pub ridge_px: f32,

    // Drifts: depth 1 against anything that isn't ice, 0 drift_px away, plus drift_noise times smooth noise
    // (noise_scale pixels across); ice below drift_threshold, a thinning stipple for stipple_band above it, then
    // snow.
    pub drift_px: f32,
    pub drift_noise: f32,
    pub noise_scale: f32,
    pub drift_threshold: f32,
    pub stipple_band: f32,

    // Snow in two tones, alternating by tile like the board's checker; rim_color where snow meets swept ice; the
    // pushed-aside ridges.
    pub snow_0: ConfigColor,
    pub snow_1: ConfigColor,
    pub rim_color: ConfigColor,
    pub ridge_color: ConfigColor,
}

pub static mut g_snow_config: MaybeUninit<SnowConfig> = MaybeUninit::uninit();

pub fn snow_config() -> &'static SnowConfig {
    unsafe { g_snow_config.assume_init_ref() }
}

const COLS: usize = 20;
const GRID_W: usize = 160;
// Rows of 8 pixels, from the row above the screen to past its bottom.
const GRID_ROWS: i32 = 24;
const GRID_H: usize = GRID_ROWS as usize * 8;

// The bottom of the level: rows from here down are never ice (and the map must not be asked for them).
const LEVEL_BOTTOM_ROW: i32 = 20;

// What a pixel is (snow.fs reads these). UNSET: its row is new to the grid and its drifts haven't been worked out
// yet. NOT_ICE: not on an ice tile.
const SWEPT: u8 = 0;
const SNOW: u8 = 1;
const RIDGE: u8 = 2;
const UNSET: u8 = 3;
const NOT_ICE: u8 = 4;

// Rows beyond each end of the grid looked at for the drifts, so the grid's own edge doesn't drift snow.
const DRIFT_MARGIN_ROWS: i32 = 2;

// A player as the snow saw them last tick.
struct SeenPlayer {
    entity_id: i32,
    feet: V2,
}

pub struct Snow {
    round_id: u8,
    // World row of grid row 0.
    top_row: i32,
    // Per grid row and column: is that tile ice (snow can lie on it).
    ice_tiles: Vec<bool>,
    // The same as ice_tiles, for DRIFT_MARGIN_ROWS more rows beyond each end of the grid.
    ice_tiles_margin: Vec<bool>,
    rows_valid: bool,
    // Per pixel: SWEPT, SNOW, RIDGE, UNSET or NOT_ICE.
    cover: Vec<u8>,
    seen_players: Vec<SeenPlayer>,

    texture: raylib_sys::Texture2D,
    shader: SnowShader,
}

impl Snow {
    pub fn new() -> Self {
        Self {
            round_id: u8::MAX,
            top_row: 0,
            ice_tiles: vec![false; COLS * GRID_ROWS as usize],
            ice_tiles_margin: vec![false; COLS * (GRID_ROWS + 2 * DRIFT_MARGIN_ROWS) as usize],
            rows_valid: false,
            cover: vec![UNSET; GRID_W * GRID_H],
            seen_players: Vec::new(),
            texture: load_cover_texture(),
            shader: SnowShader::load(),
        }
    }

    // For a new game (goto, restart).
    pub fn reset(&mut self) {
        self.round_id = u8::MAX;
        self.top_row = 0;
        self.ice_tiles.fill(false);
        self.ice_tiles_margin.fill(false);
        self.rows_valid = false;
        self.cover.fill(UNSET);
        self.seen_players.clear();
    }

    // Once per tick after the players and camera. screen_y is the top row on screen.
    pub fn tick(&mut self, map: &Map, round_id: u8, screen_y: i32, players: &[PlayerLocal]) {
        let cfg = snow_config();

        if round_id != self.round_id {
            self.round_id = round_id;
            self.cover.fill(UNSET);
            self.seen_players.clear();
            self.rows_valid = false;
        }
        if self.scroll_to(screen_y - 1) {
            self.rows_valid = false;
        }
        if !self.rows_valid {
            self.find_ice(map, round_id);
            self.drift_new_rows();
        }

        let mut seen = Vec::with_capacity(players.len());
        for player in players.iter() {
            let feet = player.pos * 8.0 + V2::new(4.0, cfg.feet_y);
            let mut prev = None;
            for p in self.seen_players.iter() {
                if p.entity_id == player.entity_id {
                    prev = Some(p.feet);
                }
            }
            seen.push(SeenPlayer { entity_id: player.entity_id, feet });

            if !cfg.enabled || !player.is_drawn() || player.water_drop > 0.0 {
                continue;
            }
            if let Some(prev) = prev {
                let moved = (feet - prev).mag();
                // More than a couple of tiles in a tick is a teleport (a respawn, a new round), not a sweep.
                if moved > 0.0 && moved < 16.0 {
                    self.sweep(prev, feet);
                }
            }
        }
        self.seen_players = seen;
    }

    fn find_ice(&mut self, map: &Map, round_id: u8) {
        let margin_rows = GRID_ROWS + 2 * DRIFT_MARGIN_ROWS;
        for m in 0..margin_rows {
            let row = self.top_row - DRIFT_MARGIN_ROWS + m;
            for x in 0..COLS {
                self.ice_tiles_margin[m as usize * COLS + x] = false;
            }
            if row >= LEVEL_BOTTOM_ROW {
                continue;
            }
            if let RowType::IcyRow(state) = &map.get_row(round_id, row).row_type {
                let wall = state.path_descr.wall_width as i32;
                for x in 0..COLS as i32 {
                    let block = x <= wall || x >= 19 - wall || state.blocks.get(x);
                    self.ice_tiles_margin[m as usize * COLS + x as usize] = !block;
                }
            }
        }
        for r in 0..GRID_ROWS as usize {
            let m = r + DRIFT_MARGIN_ROWS as usize;
            self.ice_tiles[r * COLS..(r + 1) * COLS].copy_from_slice(&self.ice_tiles_margin[m * COLS..(m + 1) * COLS]);
        }
        self.rows_valid = true;
    }

    // Works out the drifts on rows new to the grid (their pixels UNSET): the distance from each ice pixel to the
    // nearest pixel that isn't ice (a two pass distance transform over the grid plus its margin rows), into a depth.
    fn drift_new_rows(&mut self) {
        let cfg = snow_config();
        let mut any_new = false;
        for v in self.cover.iter() {
            if *v == UNSET {
                any_new = true;
                break;
            }
        }
        if !any_new {
            return;
        }

        let w = GRID_W;
        let h = (GRID_ROWS + 2 * DRIFT_MARGIN_ROWS) as usize * 8;
        let far = 1.0e6f32;
        let mut dist = vec![far; w * h];
        for y in 0..h {
            for x in 0..w {
                if !self.ice_tiles_margin[(y / 8) * COLS + x / 8] {
                    dist[y * w + x] = 0.0;
                }
            }
        }
        // Chamfer distance: straight steps 1, diagonal steps 1.414.
        let diag = std::f32::consts::SQRT_2;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let mut d = dist[i];
                if x > 0 { d = d.min(dist[i - 1] + 1.0); }
                if y > 0 {
                    d = d.min(dist[i - w] + 1.0);
                    if x > 0 { d = d.min(dist[i - w - 1] + diag); }
                    if x + 1 < w { d = d.min(dist[i - w + 1] + diag); }
                }
                dist[i] = d;
            }
        }
        for y in (0..h).rev() {
            for x in (0..w).rev() {
                let i = y * w + x;
                let mut d = dist[i];
                if x + 1 < w { d = d.min(dist[i + 1] + 1.0); }
                if y + 1 < h {
                    d = d.min(dist[i + w] + 1.0);
                    if x + 1 < w { d = d.min(dist[i + w + 1] + diag); }
                    if x > 0 { d = d.min(dist[i + w - 1] + diag); }
                }
                dist[i] = d;
            }
        }

        let drift_px = cfg.drift_px.max(0.001);
        let margin_px = DRIFT_MARGIN_ROWS as usize * 8;
        for gy in 0..GRID_H {
            for gx in 0..GRID_W {
                let i = gy * GRID_W + gx;
                if self.cover[i] != UNSET {
                    continue;
                }
                if !self.ice_tiles[(gy / 8) * COLS + gx / 8] {
                    self.cover[i] = NOT_ICE;
                    continue;
                }
                let world_y = self.top_row * 8 + gy as i32;
                let d = dist[(gy + margin_px) * w + gx];
                let depth = (1.0 - d / drift_px).clamp(0.0, 1.0)
                    + cfg.drift_noise * (smooth_noise(gx as f32, world_y as f32, cfg.noise_scale.max(1.0)) - 0.5);
                let above = depth - cfg.drift_threshold;
                self.cover[i] = if above <= 0.0 {
                    SWEPT
                }
                else if cfg.stipple_band > 0.0 && above < cfg.stipple_band {
                    // Thinning out towards the ice: kept with the chance of how far into the band it is.
                    if pixel_noise(gx as i32 + 7919, world_y) < above / cfg.stipple_band { SNOW } else { SWEPT }
                }
                else {
                    SNOW
                };
            }
        }
    }

    // Moves the grid so row 0 is world row top_row, keeping what's still on it; new rows start snowed over.
    // Whether it moved.
    fn scroll_to(&mut self, top_row: i32) -> bool {
        let shift = top_row - self.top_row;
        self.top_row = top_row;
        if shift == 0 {
            return false;
        }
        let mut new_cover = vec![UNSET; GRID_W * GRID_H];
        if shift.abs() < GRID_ROWS {
            for r in 0..GRID_ROWS {
                let old = r + shift;
                if old < 0 || old >= GRID_ROWS {
                    continue;
                }
                let (dst, src) = (r as usize * 8 * GRID_W, old as usize * 8 * GRID_W);
                new_cover[dst..dst + 8 * GRID_W].copy_from_slice(&self.cover[src..src + 8 * GRID_W]);
            }
        }
        self.cover = new_cover;
        true
    }

    // Is grid pixel (gx, gy) on an ice tile.
    fn on_ice(&self, gx: i32, gy: i32) -> bool {
        if gx < 0 || gx >= GRID_W as i32 || gy < 0 || gy >= GRID_H as i32 {
            return false;
        }
        self.ice_tiles[(gy / 8) as usize * COLS + (gx / 8) as usize]
    }

    // Clears snow in a capsule round the segment from a to b (world pixels), with a ridge just beyond it.
    fn sweep(&mut self, a: V2, b: V2) {
        let cfg = snow_config();
        let radius = cfg.sweep_radius.max(0.0);
        let reach = radius + cfg.edge_noise_px.max(0.0) + cfg.ridge_px.max(0.0) + 1.0;
        let top_px = (self.top_row * 8) as f32;
        let x0 = (a.x.min(b.x) - reach).floor() as i32;
        let x1 = (a.x.max(b.x) + reach).ceil() as i32;
        let y0 = (a.y.min(b.y) - reach - top_px).floor() as i32;
        let y1 = (a.y.max(b.y) + reach - top_px).ceil() as i32;
        for gy in y0..=y1 {
            for gx in x0..=x1 {
                if !self.on_ice(gx, gy) {
                    continue;
                }
                let world = V2::new(gx as f32 + 0.5, gy as f32 + 0.5 + top_px);
                let edge = radius + (pixel_noise(gx, gy + self.top_row * 8) * 2.0 - 1.0) * cfg.edge_noise_px;
                let d = dist_to_segment(world, a, b);
                let i = gy as usize * GRID_W + gx as usize;
                if d < edge {
                    self.cover[i] = SWEPT;
                }
                else if d < edge + cfg.ridge_px && self.cover[i] == SNOW {
                    self.cover[i] = RIDGE;
                }
            }
        }
    }

    // The snow, after the ice and its reflections, before the entities, in one pass. Inside BeginMode2D;
    // camera_target is its camera's target.
    pub fn draw(&self, camera_target: V2) {
        let cfg = snow_config();
        if !cfg.enabled {
            return;
        }
        let mut any_ice = false;
        for ice in self.ice_tiles.iter() {
            if *ice {
                any_ice = true;
                break;
            }
        }
        if !any_ice {
            return;
        }

        let top_px = (self.top_row * 8) as f32;
        unsafe {
            raylib_sys::UpdateTexture(self.texture, self.cover.as_ptr().cast());
        }
        self.shader.begin(self.texture, V2::new(0.0, top_px) - camera_target, top_px, cfg);
        unsafe {
            raylib_sys::rlSetTexture(self.texture.id);
            raylib_sys::rlBegin(raylib_sys::RL_QUADS as i32);
            raylib_sys::rlColor4ub(255, 255, 255, 255);
            raylib_sys::rlTexCoord2f(0.0, 0.0);
            raylib_sys::rlVertex2f(0.0, top_px);
            raylib_sys::rlTexCoord2f(0.0, 1.0);
            raylib_sys::rlVertex2f(0.0, top_px + GRID_H as f32);
            raylib_sys::rlTexCoord2f(1.0, 1.0);
            raylib_sys::rlVertex2f(GRID_W as f32, top_px + GRID_H as f32);
            raylib_sys::rlTexCoord2f(1.0, 0.0);
            raylib_sys::rlVertex2f(GRID_W as f32, top_px);
            raylib_sys::rlEnd();
            raylib_sys::rlSetTexture(0);
            raylib_sys::rlDrawRenderBatchActive();
            raylib_sys::EndShaderMode();
        }
    }
}

fn load_cover_texture() -> raylib_sys::Texture2D {
    let mut zeros = vec![0u8; GRID_W * GRID_H];
    let image = raylib_sys::Image {
        data: zeros.as_mut_ptr() as *mut std::ffi::c_void,
        width: GRID_W as i32,
        height: GRID_H as i32,
        mipmaps: 1,
        format: raylib_sys::PixelFormat::PIXELFORMAT_UNCOMPRESSED_GRAYSCALE as i32,
    };
    // LoadTextureFromImage copies the pixels, so the image can point at the Vec.
    unsafe { raylib_sys::LoadTextureFromImage(image) }
}

struct SnowShader {
    shader: raylib_sys::Shader,
    loc_cover: i32,
    loc_grid_size: i32,
    loc_screen_size: i32,
    loc_origin: i32,
    loc_world_top: i32,
    loc_snow_0: i32,
    loc_snow_1: i32,
    loc_rim_color: i32,
    loc_ridge_color: i32,
}

impl SnowShader {
    fn load() -> Self {
        let path = format!("{}/shaders/snow.fs", crate::resource_dir());
        let shader = unsafe { raylib_sys::LoadShader(std::ptr::null(), c_str_leaky(&path)) };
        if shader.id == unsafe { raylib_sys::rlGetShaderIdDefault() } || shader.locs.is_null() {
            err!("Could not load shader {}", path);
        }
        Self {
            shader,
            loc_cover: location(shader, "cover"),
            loc_grid_size: location(shader, "grid_size"),
            loc_screen_size: location(shader, "screen_size"),
            loc_origin: location(shader, "origin"),
            loc_world_top: location(shader, "world_top"),
            loc_snow_0: location(shader, "snow_0"),
            loc_snow_1: location(shader, "snow_1"),
            loc_rim_color: location(shader, "rim_color"),
            loc_ridge_color: location(shader, "ridge_color"),
        }
    }

    fn begin(&self, texture: raylib_sys::Texture2D, origin: V2, world_top: f32, cfg: &SnowConfig) {
        unsafe {
            raylib_sys::BeginShaderMode(self.shader);
            // After BeginShaderMode: raylib forgets bound samplers whenever it flushes a batch.
            raylib_sys::SetShaderValueTexture(self.shader, self.loc_cover, texture);
        }
        set_vec2(self.shader, self.loc_grid_size, GRID_W as f32, GRID_H as f32);
        set_vec2(self.shader, self.loc_screen_size, 160.0, 160.0);
        set_vec2(self.shader, self.loc_origin, origin.x, origin.y);
        set_float(self.shader, self.loc_world_top, world_top);
        set_color(self.shader, self.loc_snow_0, *cfg.snow_0);
        set_color(self.shader, self.loc_snow_1, *cfg.snow_1);
        set_color(self.shader, self.loc_rim_color, *cfg.rim_color);
        set_color(self.shader, self.loc_ridge_color, *cfg.ridge_color);
    }
}

fn location(shader: raylib_sys::Shader, name: &str) -> i32 {
    let loc = unsafe { raylib_sys::GetShaderLocation(shader, c_str_leaky(name)) };
    if loc == -1 {
        err!("Could not find '{}' in the snow shader", name);
    }
    loc
}

fn set_float(shader: raylib_sys::Shader, loc: i32, value: f32) {
    unsafe {
        raylib_sys::SetShaderValue(shader, loc, (&value as *const f32).cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_FLOAT as i32);
    }
}

fn set_vec2(shader: raylib_sys::Shader, loc: i32, x: f32, y: f32) {
    let values = [x, y];
    unsafe {
        raylib_sys::SetShaderValue(shader, loc, values.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC2 as i32);
    }
}

fn set_color(shader: raylib_sys::Shader, loc: i32, col: raylib_sys::Color) {
    let values = [col.r as f32 / 255.0, col.g as f32 / 255.0, col.b as f32 / 255.0, col.a as f32 / 255.0];
    unsafe {
        raylib_sys::SetShaderValue(shader, loc, values.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC4 as i32);
    }
}

fn dist_to_segment(p: V2, a: V2, b: V2) -> f32 {
    let ab = b - a;
    let len2 = ab.mag2();
    let t = if len2 > 0.0 { ((p - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
    p.dist(a + ab * t)
}

// A fixed value in 0..1 per world pixel, so ragged edges stay put.
fn pixel_noise(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6b343) ^ (y as u32).wrapping_mul(0xd8163841);
    h ^= h >> 13;
    h = h.wrapping_mul(0x85ebca6b);
    h ^= h >> 16;
    (h & 0xffff) as f32 / 65535.0
}

// Smooth value noise in 0..1 at world pixel (x, y), on a lattice scale pixels apart.
fn smooth_noise(x: f32, y: f32, scale: f32) -> f32 {
    let fx = x / scale;
    let fy = y / scale;
    let x0 = fx.floor();
    let y0 = fy.floor();
    let tx = fx - x0;
    let ty = fy - y0;
    // Smoothstep, so the lattice doesn't show.
    let sx = tx * tx * (3.0 - 2.0 * tx);
    let sy = ty * ty * (3.0 - 2.0 * ty);
    let (ix, iy) = (x0 as i32, y0 as i32);
    let a = pixel_noise(ix, iy);
    let b = pixel_noise(ix + 1, iy);
    let c = pixel_noise(ix, iy + 1);
    let d = pixel_noise(ix + 1, iy + 1);
    let top = a + (b - a) * sx;
    let bottom = c + (d - c) * sx;
    top + (bottom - top) * sy
}
