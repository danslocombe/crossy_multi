// Snow on the ice: every ice tile starts covered, and players sweep it away where they go, revealing the ice (and
// its reflections) underneath. A grid of what each game pixel is (snow, swept ice, or a ridge of snow pushed aside)
// over the rows on screen, anchored to world rows like the water's grid, reset each round. Each tick, for each
// player on the ice, a capsule along the path their feet took since last tick (a hop between tiles, a slide across
// several) is cleared, its edge ragged by fixed per-pixel noise, and the snow just beside it becomes a ridge.
//
// Drawn after the ice and its reflections (snow is matte and covers them), before the entities: untouched tiles as
// whole squares in two soft tones like the board's checker, touched tiles pixel by pixel (snow, a darker rim where
// it meets swept ice, ridges). Stepped in Client::tick; drawing only reads.

use std::mem::MaybeUninit;

use crossy_multi_core::{map::{Map, RowType}, math::V2};
use fields_iter::FieldsInspect;

use crate::{config_types::ConfigColor, player_local::PlayerLocal};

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

// What a pixel is.
const SWEPT: u8 = 0;
const SNOW: u8 = 1;
const RIDGE: u8 = 2;

// A player as the snow saw them last tick.
struct SeenPlayer {
    entity_id: i32,
    feet: V2,
}

pub struct Snow {
    round_id: u8,
    // World row of grid row 0.
    top_row: i32,
    // Per grid row and column: is that tile ice (snow can lie on it), and has it been swept at all (if not it's
    // drawn as a whole square).
    ice_tiles: Vec<bool>,
    touched_tiles: Vec<bool>,
    rows_valid: bool,
    // Per pixel: SWEPT, SNOW or RIDGE.
    cover: Vec<u8>,
    seen_players: Vec<SeenPlayer>,
}

impl Snow {
    pub fn new() -> Self {
        Self {
            round_id: u8::MAX,
            top_row: 0,
            ice_tiles: vec![false; COLS * GRID_ROWS as usize],
            touched_tiles: vec![false; COLS * GRID_ROWS as usize],
            rows_valid: false,
            cover: vec![SNOW; GRID_W * GRID_H],
            seen_players: Vec::new(),
        }
    }

    // Once per tick after the players and camera. screen_y is the top row on screen.
    pub fn tick(&mut self, map: &Map, round_id: u8, screen_y: i32, players: &[PlayerLocal]) {
        let cfg = snow_config();

        if round_id != self.round_id {
            self.round_id = round_id;
            self.cover.fill(SNOW);
            self.touched_tiles.fill(false);
            self.seen_players.clear();
            self.rows_valid = false;
        }
        if self.scroll_to(screen_y - 1) {
            self.rows_valid = false;
        }
        if !self.rows_valid {
            self.find_ice(map, round_id);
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
        for r in 0..GRID_ROWS {
            let row = self.top_row + r;
            for x in 0..COLS {
                self.ice_tiles[r as usize * COLS + x] = false;
            }
            if row >= LEVEL_BOTTOM_ROW {
                continue;
            }
            if let RowType::IcyRow(state) = &map.get_row(round_id, row).row_type {
                let wall = state.path_descr.wall_width as i32;
                for x in 0..COLS as i32 {
                    let block = x <= wall || x >= 19 - wall || state.blocks.get(x);
                    self.ice_tiles[r as usize * COLS + x as usize] = !block;
                }
            }
        }
        self.rows_valid = true;
    }

    // Moves the grid so row 0 is world row top_row, keeping what's still on it; new rows start snowed over.
    // Whether it moved.
    fn scroll_to(&mut self, top_row: i32) -> bool {
        let shift = top_row - self.top_row;
        self.top_row = top_row;
        if shift == 0 {
            return false;
        }
        let mut new_cover = vec![SNOW; GRID_W * GRID_H];
        let mut new_touched = vec![false; COLS * GRID_ROWS as usize];
        if shift.abs() < GRID_ROWS {
            for r in 0..GRID_ROWS {
                let old = r + shift;
                if old < 0 || old >= GRID_ROWS {
                    continue;
                }
                let (dst, src) = (r as usize * 8 * GRID_W, old as usize * 8 * GRID_W);
                new_cover[dst..dst + 8 * GRID_W].copy_from_slice(&self.cover[src..src + 8 * GRID_W]);
                let (dst, src) = (r as usize * COLS, old as usize * COLS);
                new_touched[dst..dst + COLS].copy_from_slice(&self.touched_tiles[src..src + COLS]);
            }
        }
        self.cover = new_cover;
        self.touched_tiles = new_touched;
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
                else {
                    continue;
                }
                self.touched_tiles[(gy / 8) as usize * COLS + (gx / 8) as usize] = true;
            }
        }
    }

    // The snow, after the ice and its reflections, before the entities. Inside BeginMode2D.
    pub fn draw(&self) {
        let cfg = snow_config();
        if !cfg.enabled {
            return;
        }
        let top_px = self.top_row * 8;
        for r in 0..GRID_ROWS as usize {
            for x in 0..COLS {
                let t = r * COLS + x;
                if !self.ice_tiles[t] {
                    continue;
                }
                let row = self.top_row + r as i32;
                let snow = if (x as i32 + row).rem_euclid(2) == 0 { *cfg.snow_0 } else { *cfg.snow_1 };
                let tx = (x * 8) as i32;
                let ty = top_px + (r * 8) as i32;
                if !self.touched_tiles[t] {
                    unsafe { raylib_sys::DrawRectangle(tx, ty, 8, 8, snow) };
                    continue;
                }
                for py in 0..8 {
                    for px in 0..8 {
                        let gx = (x * 8 + px) as i32;
                        let gy = (r * 8 + py) as i32;
                        let col = match self.cover[gy as usize * GRID_W + gx as usize] {
                            SWEPT => continue,
                            RIDGE => *cfg.ridge_color,
                            _ => {
                                if self.next_to_swept(gx, gy) { *cfg.rim_color } else { snow }
                            }
                        };
                        unsafe { raylib_sys::DrawPixel(gx, top_px + gy, col) };
                    }
                }
            }
        }
    }

    // A snow pixel beside swept ice (4-neighbours), for the rim.
    fn next_to_swept(&self, gx: i32, gy: i32) -> bool {
        let neighbours = [(gx - 1, gy), (gx + 1, gy), (gx, gy - 1), (gx, gy + 1)];
        for (nx, ny) in neighbours {
            if self.on_ice(nx, ny) && self.cover[ny as usize * GRID_W + nx as usize] == SWEPT {
                return true;
            }
        }
        false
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
