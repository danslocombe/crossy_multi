// Wear: where players go wears paths into the ground. Each move between neighbouring tiles (a hop, or being pushed,
// which wears more) adds to that edge's count; each used edge draws as a capsule between the two tiles' foot points,
// wider the more it's used, and the worn ground is the union of them: bare earth, a darker rim, and a dithered fringe
// of darker specks fading out into the clean ground, with fixed per-pixel noise so the edges are ragged. So a route
// wears a path, and a busy 2x2 of tiles wears a whole patch (the capsules round it close over the middle once they're
// half a tile wide) instead of separate blobs.
//
// Edge counts are kept over the rows on screen (anchored to world rows, shifted as the camera scrolls, cleared each
// round). Grass-coloured ground only. Stepped in Client::tick, which works out each pixel's level when the edges
// change; drawn after the background, under the grass.

use std::mem::MaybeUninit;

use crossy_multi_core::{game::GameState, map::{Map, RowType}, math::V2, player::MoveState};
use fields_iter::FieldsInspect;

use crate::{config_types::ConfigColor, player_local::PlayerLocal};

#[derive(Debug, Default, FieldsInspect)]
pub struct WearConfig {
    pub enabled: bool,

    // Where in a tile its edges meet: foot_y pixels below its top, in the middle across.
    pub foot_y: f32,
    // Added to an edge per move along it: a hop, and a move where the player was pushed.
    pub hop_wear: f32,
    pub push_wear: f32,
    // An edge's capsule radius: radius_per_use per unit of wear, less radius_start, up to radius_max (at most a tile).
    pub radius_per_use: f32,
    pub radius_start: f32,
    pub radius_max: f32,
    // The capsule's outer rim_px pixels draw edge_color; then a fringe_px band of edge_color specks thinning out
    // (ordered dither). Inside the rim draws bare_color. Edges are moved in or out by up to edge_noise_px per pixel.
    pub rim_px: f32,
    pub fringe_px: f32,
    pub edge_noise_px: f32,
    pub bare_color: ConfigColor,
    pub bare_opacity: f32,
    pub edge_color: ConfigColor,
    pub edge_opacity: f32,
}

pub static mut g_wear_config: MaybeUninit<WearConfig> = MaybeUninit::uninit();

pub fn wear_config() -> &'static WearConfig {
    unsafe { g_wear_config.assume_init_ref() }
}

const COLS: i32 = 20;
const GRID_W: usize = 160;
// Rows of 8 pixels, from the row above the screen to past its bottom.
const GRID_ROWS: i32 = 24;
const GRID_H: usize = GRID_ROWS as usize * 8;

// The bottom of the level: rows from here down are never ground (and the map must not be asked for them).
const LEVEL_BOTTOM_ROW: i32 = 20;

const LEVEL_NONE: u8 = 0;
const LEVEL_EDGE: u8 = 1;
const LEVEL_BARE: u8 = 2;

const BAYER_4X4: [f32; 16] = [
    0.0, 8.0, 2.0, 10.0,
    12.0, 4.0, 14.0, 6.0,
    3.0, 11.0, 1.0, 9.0,
    15.0, 7.0, 13.0, 5.0,
];

// A player as the wear saw them last tick.
struct SeenPlayer {
    entity_id: i32,
    moving: bool,
    // Where the current (or last) move started, in tiles, and whether they've been pushed during it.
    move_from: V2,
    pushed: bool,
}

pub struct Wear {
    round_id: u8,
    // World row of grid row 0.
    top_row: i32,
    // Per grid row of 8 pixels: is it ground that wears.
    worn_rows: [bool; GRID_ROWS as usize],
    rows_valid: bool,
    // Per grid row and column: how worn the edge from tile (x, row) to (x + 1, row) is (right), and to (x, row + 1)
    // (down).
    right_edges: Vec<f32>,
    down_edges: Vec<f32>,
    // What each pixel draws as (LEVEL_*), worked out in tick when the edges or the settings change, so drawing only
    // reads it.
    levels: Vec<u8>,
    levels_valid: bool,
    // The settings levels were worked out with.
    levels_settings: [f32; 8],
    seen_players: Vec<SeenPlayer>,
}

// Ground that wears: rows drawn with the grass checker.
fn is_worn_ground(row_type: &RowType) -> bool {
    match row_type {
        RowType::River(_) | RowType::LobbyRiver | RowType::Road(_) | RowType::IcyRow(_) => false,
        _ => true,
    }
}

impl Wear {
    pub fn new() -> Self {
        Self {
            round_id: u8::MAX,
            top_row: 0,
            worn_rows: [false; GRID_ROWS as usize],
            rows_valid: false,
            right_edges: vec![0.0; (GRID_ROWS * COLS) as usize],
            down_edges: vec![0.0; (GRID_ROWS * COLS) as usize],
            levels: vec![LEVEL_NONE; GRID_W * GRID_H],
            levels_valid: false,
            levels_settings: [0.0; 8],
            seen_players: Vec::new(),
        }
    }

    // For a new game (goto, restart).
    pub fn reset(&mut self) {
        self.round_id = u8::MAX;
        self.top_row = 0;
        self.worn_rows = [false; GRID_ROWS as usize];
        self.rows_valid = false;
        self.right_edges.fill(0.0);
        self.down_edges.fill(0.0);
        self.levels.fill(LEVEL_NONE);
        self.levels_valid = false;
        self.seen_players.clear();
    }

    // Once per tick after the players and camera. screen_y is the top row on screen; state is the simulation's top
    // state, for who's being pushed.
    pub fn tick(&mut self, map: &Map, state: &GameState, screen_y: i32, players: &[PlayerLocal]) {
        let cfg = wear_config();
        let round_id = state.get_round_id();

        if round_id != self.round_id {
            self.round_id = round_id;
            self.right_edges.fill(0.0);
            self.down_edges.fill(0.0);
            self.rows_valid = false;
            self.levels_valid = false;
        }

        if self.scroll_to(screen_y - 1) {
            self.rows_valid = false;
            self.levels_valid = false;
        }

        // Rows don't change once generated, so only look again when the grid moves.
        if !self.rows_valid {
            for r in 0..GRID_ROWS {
                let row = self.top_row + r;
                self.worn_rows[r as usize] = row < LEVEL_BOTTOM_ROW && is_worn_ground(&map.get_row(round_id, row).row_type);
            }
            self.rows_valid = true;
        }

        // Moves are counted even while it's off (it's cheap), so turning it on shows the paths so far.
        let mut seen = Vec::with_capacity(players.len());
        for player in players.iter() {
            let mut was_moving = player.moving;
            let mut move_from = player.pos;
            let mut pushed = false;
            for prev in self.seen_players.iter() {
                if prev.entity_id == player.entity_id {
                    was_moving = prev.moving;
                    move_from = prev.move_from;
                    pushed = prev.pushed;
                }
            }

            // A move starts from where the player stood.
            if player.moving && !was_moving {
                move_from = player.pos;
                pushed = false;
            }

            if player.moving {
                if let Some(player_state) = state.player_states.get(player.player_id) {
                    if let MoveState::Moving(moving) = &player_state.move_state {
                        if moving.push_info.pushed_by.is_some() {
                            pushed = true;
                        }
                    }
                }
            }

            // Arriving: wear the edge between the tiles.
            if was_moving && !player.moving && player.is_drawn() {
                let amount = if pushed { cfg.push_wear } else { cfg.hop_wear };
                self.wear_edge(move_from, player.pos, amount);
            }

            seen.push(SeenPlayer { entity_id: player.entity_id, moving: player.moving, move_from, pushed });
        }
        self.seen_players = seen;

        if !cfg.enabled {
            return;
        }

        let settings = [cfg.foot_y, cfg.radius_per_use, cfg.radius_start, cfg.radius_max, cfg.rim_px, cfg.fringe_px, cfg.edge_noise_px, 0.0];
        if settings != self.levels_settings {
            self.levels_valid = false;
        }
        if !self.levels_valid {
            self.update_levels();
            self.levels_settings = settings;
        }
    }

    // Moves the grid so row 0 is world row top_row, keeping what's still on it; new rows start unworn. Whether it
    // moved.
    fn scroll_to(&mut self, top_row: i32) -> bool {
        let shift = top_row - self.top_row;
        self.top_row = top_row;
        if shift == 0 {
            return false;
        }

        let mut new_right = vec![0.0; (GRID_ROWS * COLS) as usize];
        let mut new_down = vec![0.0; (GRID_ROWS * COLS) as usize];
        for r in 0..GRID_ROWS {
            let old = r + shift;
            if old < 0 || old >= GRID_ROWS {
                continue;
            }
            let dst = (r * COLS) as usize;
            let src = (old * COLS) as usize;
            new_right[dst..dst + COLS as usize].copy_from_slice(&self.right_edges[src..src + COLS as usize]);
            new_down[dst..dst + COLS as usize].copy_from_slice(&self.down_edges[src..src + COLS as usize]);
        }
        self.right_edges = new_right;
        self.down_edges = new_down;
        true
    }

    // Adds wear to the edge between the tiles at from and to (tiles), if they're neighbours on the grid and either is
    // ground that wears.
    fn wear_edge(&mut self, from: V2, to: V2, amount: f32) {
        let fx = from.x.round() as i32;
        let fy = from.y.round() as i32;
        let tx = to.x.round() as i32;
        let ty = to.y.round() as i32;
        if (fx - tx).abs() + (fy - ty).abs() != 1 {
            return;
        }
        let (x, row, right) = if fy == ty { (fx.min(tx), fy, true) } else { (fx, fy.min(ty), false) };
        let r = row - self.top_row;
        if x < 0 || x >= COLS || r < 0 || r >= GRID_ROWS {
            return;
        }
        let other_r = if right { r } else { r + 1 };
        let other_worn = other_r < GRID_ROWS && self.worn_rows[other_r as usize];
        if !self.worn_rows[r as usize] && !other_worn {
            return;
        }
        let i = (r * COLS + x) as usize;
        if right {
            self.right_edges[i] += amount;
        }
        else {
            self.down_edges[i] += amount;
        }
        self.levels_valid = false;
    }

    // Works out every pixel's level: how far inside the nearest edge's capsule it is (plus its noise) against the
    // rim and fringe.
    // @Perf the whole grid on any change (every move); only the tiles round the changed edge need it.
    fn update_levels(&mut self) {
        let cfg = wear_config();
        let radius_max = cfg.radius_max.clamp(0.0, 8.0);
        let margin = (radius_max + cfg.edge_noise_px.max(0.0) + cfg.fringe_px.max(0.0)).ceil() as i32 + 1;

        // How far inside the nearest capsule each pixel is (negative outside).
        let mut field = vec![f32::MIN; GRID_W * GRID_H];
        for r in 0..GRID_ROWS {
            for x in 0..COLS {
                let i = (r * COLS + x) as usize;
                for right in [true, false] {
                    let wear = if right { self.right_edges[i] } else { self.down_edges[i] };
                    if wear <= 0.0 {
                        continue;
                    }
                    let radius = (cfg.radius_per_use * wear).min(radius_max) - cfg.radius_start;
                    // Grid pixel positions of the two tiles' foot points.
                    let a = V2::new((x * 8) as f32 + 4.0, (r * 8) as f32 + cfg.foot_y);
                    let b = if right { a + V2::new(8.0, 0.0) } else { a + V2::new(0.0, 8.0) };
                    let x0 = (a.x as i32 - margin).max(0);
                    let x1 = (b.x as i32 + margin).min(GRID_W as i32 - 1);
                    let y0 = (a.y as i32 - margin).max(0);
                    let y1 = (b.y as i32 + margin).min(GRID_H as i32 - 1);
                    for py in y0..=y1 {
                        for px in x0..=x1 {
                            let p = V2::new(px as f32 + 0.5, py as f32 + 0.5);
                            let inside = radius - dist_to_segment(p, a, b);
                            let j = py as usize * GRID_W + px as usize;
                            if inside > field[j] {
                                field[j] = inside;
                            }
                        }
                    }
                }
            }
        }

        for gy in 0..GRID_H {
            for gx in 0..GRID_W {
                let j = gy * GRID_W + gx;
                if !self.worn_rows[gy / 8] || field[j] == f32::MIN {
                    self.levels[j] = LEVEL_NONE;
                    continue;
                }
                let x = gx as i32;
                let y = self.top_row * 8 + gy as i32;
                let f = field[j] + (pixel_noise(x, y) * 2.0 - 1.0) * cfg.edge_noise_px;
                self.levels[j] = if f >= cfg.rim_px {
                    LEVEL_BARE
                }
                else if f >= 0.0 {
                    LEVEL_EDGE
                }
                else if cfg.fringe_px > 0.0 && f > -cfg.fringe_px {
                    // Thinning out across the fringe: every pixel at its inner edge, none at its outer.
                    let t = 1.0 + f / cfg.fringe_px;
                    let threshold = (BAYER_4X4[((y.rem_euclid(4)) * 4 + x.rem_euclid(4)) as usize] + 0.5) / 16.0;
                    if t > threshold { LEVEL_EDGE } else { LEVEL_NONE }
                }
                else {
                    LEVEL_NONE
                };
            }
        }
        self.levels_valid = true;
    }

    // Bare ground, its rim and fringe, after the background and under the grass. Inside BeginMode2D.
    pub fn draw(&self) {
        let cfg = wear_config();
        if !cfg.enabled {
            return;
        }
        let bare = crate::sprites::with_opacity(*cfg.bare_color, cfg.bare_opacity);
        let edge = crate::sprites::with_opacity(*cfg.edge_color, cfg.edge_opacity);
        let top_px = self.top_row * 8;

        for gy in 0..GRID_H {
            let row_start = gy * GRID_W;
            for gx in 0..GRID_W {
                let col = match self.levels[row_start + gx] {
                    LEVEL_BARE => bare,
                    LEVEL_EDGE => edge,
                    _ => continue,
                };
                unsafe { raylib_sys::DrawPixel(gx as i32, top_px + gy as i32, col) };
            }
        }
    }
}

fn dist_to_segment(p: V2, a: V2, b: V2) -> f32 {
    let ab = b - a;
    let len2 = ab.mag2();
    let t = if len2 > 0.0 { ((p - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
    p.dist(a + ab * t)
}

// A fixed value in 0..1 per world pixel, so ragged edges stay put as wear grows.
fn pixel_noise(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6b343) ^ (y as u32).wrapping_mul(0xd8163841);
    h ^= h >> 13;
    h = h.wrapping_mul(0x85ebca6b);
    h ^= h >> 16;
    (h & 0xffff) as f32 / 65535.0
}
