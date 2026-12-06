// Wear: where players go leaves marks on the ground. A grid of how worn each game pixel is, over the rows on screen
// (anchored to world rows, shifted as the camera scrolls, cleared each round). Each landing adds two foot dabs across
// the hop, jittered a pixel so repeat landings spread; each push-off adds a short scuff behind. Wear only adds up
// (capped at 1), and drawing maps the total to a few crisp levels: a faint print, bare earth, and a darker rim round
// the bare ground. One landing leaves two small prints; a few on the same spot wear a bare patch; a route everyone
// takes becomes a path.
//
// Grass-coloured ground only for now. Stepped in Client::tick; drawn after the background, under the grass.

use std::mem::MaybeUninit;

use crossy_multi_core::{map::{Map, RowType}, math::V2};
use fields_iter::FieldsInspect;
use froggy_rand::FroggyRand;

use crate::{config_types::ConfigColor, player_local::PlayerLocal};

#[derive(Debug, Default, FieldsInspect)]
pub struct WearConfig {
    pub enabled: bool,

    // Feet: foot_y pixels below the top of the player's tile, foot_spacing pixels apart across the hop. Each foot
    // adds dab at its pixel and the one behind it (along the hop) and dab * dab_edge at the pixels round those, moved
    // up to jitter_px pixels either way.
    pub foot_y: f32,
    pub foot_spacing: f32,
    pub dab: f32,
    pub dab_edge: f32,
    pub jitter_px: i32,
    // Pushing off: scuff_len pixels behind where the hop started, scuff at the start fading along it.
    pub scuff: f32,
    pub scuff_len: i32,

    // Drawing: wear from print_threshold draws print_color, from bare_threshold bare_color; ground next to bare
    // ground that isn't itself bare draws rim_color. Each blended over the ground at its opacity.
    pub print_threshold: f32,
    pub bare_threshold: f32,
    pub print_color: ConfigColor,
    pub print_opacity: f32,
    pub bare_color: ConfigColor,
    pub bare_opacity: f32,
    pub rim_color: ConfigColor,
    pub rim_opacity: f32,
}

pub static mut g_wear_config: MaybeUninit<WearConfig> = MaybeUninit::uninit();

pub fn wear_config() -> &'static WearConfig {
    unsafe { g_wear_config.assume_init_ref() }
}

const GRID_W: usize = 160;
// Rows of 8 pixels, from the row above the screen to past its bottom.
const GRID_ROWS: i32 = 24;
const GRID_H: usize = GRID_ROWS as usize * 8;

// The bottom of the level: rows from here down are never ground (and the map must not be asked for them).
const LEVEL_BOTTOM_ROW: i32 = 20;

// A player as the wear saw them last tick.
struct SeenPlayer {
    entity_id: i32,
    moving: bool,
    // Where the current (or last) hop started, in tiles, and whether its push-off has been stamped.
    hop_from: V2,
    departure_done: bool,
}

pub struct Wear {
    round_id: u8,
    // World row of grid row 0.
    top_row: i32,
    // Per grid row of 8 pixels: is it ground that wears.
    worn_rows: [bool; GRID_ROWS as usize],
    rows_valid: bool,
    wear: Vec<f32>,
    // What each pixel draws as, from wear: LEVEL_NONE, LEVEL_PRINT, LEVEL_RIM or LEVEL_BARE. Worked out in tick when
    // wear changed (levels_valid false), so drawing only reads it.
    levels: Vec<u8>,
    levels_valid: bool,
    // The thresholds levels were worked out with.
    levels_valid_for: (f32, f32),
    seen_players: Vec<SeenPlayer>,
    t: i32,
}

const LEVEL_NONE: u8 = 0;
const LEVEL_PRINT: u8 = 1;
const LEVEL_RIM: u8 = 2;
const LEVEL_BARE: u8 = 3;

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
            wear: vec![0.0; GRID_W * GRID_H],
            levels: vec![LEVEL_NONE; GRID_W * GRID_H],
            levels_valid: false,
            levels_valid_for: (0.0, 0.0),
            seen_players: Vec::new(),
            t: 0,
        }
    }

    // Once per tick after the players and camera. screen_y is the top row on screen.
    pub fn tick(&mut self, map: &Map, round_id: u8, screen_y: i32, players: &[PlayerLocal]) {
        let cfg = wear_config();
        self.t += 1;

        if round_id != self.round_id {
            self.round_id = round_id;
            self.wear.fill(0.0);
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

        if !cfg.enabled {
            self.seen_players.clear();
            return;
        }

        // Thresholds are config, so a live edit redraws too.
        if self.levels_valid_for != (cfg.print_threshold, cfg.bare_threshold) {
            self.levels_valid = false;
        }

        let mut seen = Vec::with_capacity(players.len());
        for player in players.iter() {
            let mut was_moving = player.moving;
            let mut hop_from = player.pos;
            let mut departure_done = true;
            for prev in self.seen_players.iter() {
                if prev.entity_id == player.entity_id {
                    was_moving = prev.moving;
                    hop_from = prev.hop_from;
                    departure_done = prev.departure_done;
                }
            }

            // A hop starts from where the player stood.
            if player.moving && !was_moving {
                hop_from = player.pos;
                departure_done = false;
            }

            let on_ground = player.is_drawn() && player.water_drop <= 0.0;

            // Pushing off: once the hop has visibly left its tile, its direction is known.
            if player.moving && !departure_done {
                let delta = player.pos - hop_from;
                if delta.x.abs() > 0.05 || delta.y.abs() > 0.05 {
                    departure_done = true;
                    if on_ground {
                        self.stamp_scuff(hop_from, axis_dir(delta));
                    }
                }
            }

            // Landing.
            if was_moving && !player.moving && on_ground {
                let dir = axis_dir(player.pos - hop_from);
                self.stamp_feet(player.entity_id, player.pos, dir);
            }

            seen.push(SeenPlayer { entity_id: player.entity_id, moving: player.moving, hop_from, departure_done });
        }
        self.seen_players = seen;

        if !self.levels_valid {
            self.update_levels();
        }
    }

    fn update_levels(&mut self) {
        let cfg = wear_config();
        for gy in 0..GRID_H {
            for gx in 0..GRID_W {
                let i = gy * GRID_W + gx;
                let w = self.wear[i];
                let x = gx as i32;
                let y = self.top_row * 8 + gy as i32;
                self.levels[i] = if !self.worn_rows[gy / 8] {
                    LEVEL_NONE
                }
                else if w >= cfg.bare_threshold {
                    LEVEL_BARE
                }
                else if self.next_to_bare(x, y) {
                    LEVEL_RIM
                }
                else if w >= cfg.print_threshold {
                    LEVEL_PRINT
                }
                else {
                    LEVEL_NONE
                };
            }
        }
        self.levels_valid = true;
        self.levels_valid_for = (cfg.print_threshold, cfg.bare_threshold);
    }

    // Moves the grid so row 0 is world row top_row, keeping what's still on it; new rows start unworn. Whether it
    // moved.
    fn scroll_to(&mut self, top_row: i32) -> bool {
        let shift = top_row - self.top_row;
        self.top_row = top_row;
        if shift == 0 {
            return false;
        }
        if shift.abs() >= GRID_ROWS {
            self.wear.fill(0.0);
            return true;
        }

        // New grid pixel row y was old pixel row y + shift * 8.
        let shift_px = shift as isize * 8;
        let mut new_wear = vec![0.0; GRID_W * GRID_H];
        for y in 0..GRID_H as isize {
            let old_y = y + shift_px;
            if old_y < 0 || old_y >= GRID_H as isize {
                continue;
            }
            let dst = y as usize * GRID_W;
            let src = old_y as usize * GRID_W;
            new_wear[dst..dst + GRID_W].copy_from_slice(&self.wear[src..src + GRID_W]);
        }
        self.wear = new_wear;
        true
    }

    // The grid cell of world pixel (x, y), if it's on wearing ground in the grid.
    fn cell(&self, x: i32, y: i32) -> Option<usize> {
        let gy = y - self.top_row * 8;
        if x < 0 || x >= GRID_W as i32 || gy < 0 || gy >= GRID_H as i32 {
            return None;
        }
        if !self.worn_rows[(gy / 8) as usize] {
            return None;
        }
        Some(gy as usize * GRID_W + x as usize)
    }

    fn add(&mut self, x: i32, y: i32, amount: f32) {
        if let Some(i) = self.cell(x, y) {
            self.wear[i] = (self.wear[i] + amount).min(1.0);
            self.levels_valid = false;
        }
    }

    // Two feet side by side across the hop, at a player standing at pos (tiles).
    fn stamp_feet(&mut self, entity_id: i32, pos: V2, dir: V2) {
        let cfg = wear_config();
        let center = pos * 8.0 + V2::new(4.0, cfg.foot_y);
        let across = V2::new(-dir.y, dir.x);
        let jitter = cfg.jitter_px.max(0);
        let rand = FroggyRand::from_hash((self.t, entity_id, (center.x * 4.0) as i32, (center.y * 4.0) as i32));
        for foot in 0..2 {
            let side = if foot == 0 { -0.5 } else { 0.5 };
            let p = center + across * (side * cfg.foot_spacing);
            let x = p.x.floor() as i32 + rand.gen_usize_range(("jx", foot), 0, (jitter * 2) as usize) as i32 - jitter;
            let y = p.y.floor() as i32 + rand.gen_usize_range(("jy", foot), 0, (jitter * 2) as usize) as i32 - jitter;
            // The print: this pixel and the one behind it, the heel.
            let bx = x - dir.x as i32;
            let by = y - dir.y as i32;
            self.add(x, y, cfg.dab);
            self.add(bx, by, cfg.dab);
            // Spill round it, so prints that land close together join up.
            let edge = cfg.dab * cfg.dab_edge;
            let ax = across.x.round() as i32;
            let ay = across.y.round() as i32;
            self.add(x + ax, y + ay, edge);
            self.add(x - ax, y - ay, edge);
            self.add(bx + ax, by + ay, edge);
            self.add(bx - ax, by - ay, edge);
            self.add(x + dir.x as i32, y + dir.y as i32, edge);
        }
    }

    // A short streak behind where a hop started (pos in tiles), pointing back against the hop.
    fn stamp_scuff(&mut self, pos: V2, dir: V2) {
        let cfg = wear_config();
        let len = cfg.scuff_len.max(0);
        let start = pos * 8.0 + V2::new(4.0, cfg.foot_y);
        for i in 0..len {
            let p = start - dir * i as f32;
            let fade = 1.0 - i as f32 / len as f32;
            self.add(p.x.floor() as i32, p.y.floor() as i32, cfg.scuff * fade);
        }
    }

    // Prints, bare ground and its rim, after the background and under the grass. Inside BeginMode2D.
    pub fn draw(&self) {
        let cfg = wear_config();
        if !cfg.enabled {
            return;
        }
        let print = crate::sprites::with_opacity(*cfg.print_color, cfg.print_opacity);
        let bare = crate::sprites::with_opacity(*cfg.bare_color, cfg.bare_opacity);
        let rim = crate::sprites::with_opacity(*cfg.rim_color, cfg.rim_opacity);
        let top_px = self.top_row * 8;

        for gy in 0..GRID_H {
            let row_start = gy * GRID_W;
            for gx in 0..GRID_W {
                let col = match self.levels[row_start + gx] {
                    LEVEL_PRINT => print,
                    LEVEL_RIM => rim,
                    LEVEL_BARE => bare,
                    _ => continue,
                };
                unsafe { raylib_sys::DrawPixel(gx as i32, top_px + gy as i32, col) };
            }
        }
    }

    fn next_to_bare(&self, x: i32, y: i32) -> bool {
        let threshold = wear_config().bare_threshold;
        let neighbours = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)];
        for (nx, ny) in neighbours {
            if let Some(i) = self.cell(nx, ny) {
                if self.wear[i] >= threshold {
                    return true;
                }
            }
        }
        false
    }
}

// The main axis of a hop's movement, as a unit vector; straight up if it didn't move.
fn axis_dir(delta: V2) -> V2 {
    if delta.x.abs() > delta.y.abs() {
        V2::new(delta.x.signum(), 0.0)
    }
    else if delta.y != 0.0 {
        V2::new(0.0, delta.y.signum())
    }
    else {
        V2::new(0.0, -1.0)
    }
}
