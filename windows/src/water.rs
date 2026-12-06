// River water: a height grid over the river rows on screen, stepped as a damped wave each tick and drawn by
// resources/shaders/water.fs: the checker underneath shifted by the slope (the bed pass) and crests, troughs and
// foam over it (the surface pass); flat water draws nothing. The reflection band bends with it too (mirror.fs). Getting on
// or off a log or the raft and drowning push it, and the leading and trailing edges of moving logs make wakes. Droplets thrown up
// by splashes arc through the air and ripple the water where they come down.
//
// The grid is one cell per game pixel, GRID_W x GRID_ROWS rows of 8 pixels, anchored to world rows: row 0 is
// world row top_row, and when the camera scrolls a row the contents shift with it. Only water rows (River,
// LobbyRiver) are stepped; land rows and the screen edges are walls. Never asks the map for rows below the
// bottom of the level (y 20): it generates forever.
//
// Visual only: stepped in Client::tick, drawn without changing anything.

use std::mem::MaybeUninit;

use crossy_multi_core::{crossy_ruleset::CrossyRulesetFST, map::{obstacle_row::ObstaclePublic, Map, RowType}, math::V2};
use fields_iter::FieldsInspect;
use froggy_rand::{FroggyGenArgs, FroggyRand};

use crate::{c_str_leaky, config_types::ConfigColor, player_local::PlayerLocal, reflection::{WaterBlock, WaterRipples}};

#[derive(Debug, Default, FieldsInspect)]
pub struct WaterConfig {
    pub enabled: bool,

    // Wave step: how strongly each cell is pulled towards its neighbours (stable below 0.5), the velocity kept
    // per step, and steps per tick (more spreads faster).
    pub wave_speed: f32,
    pub damping: f32,
    pub steps_per_tick: i32,
    // Pull of each cell back to the rest level, per step, so pushes that don't balance (a log group half off
    // screen) can't raise or lower the whole river.
    pub restore: f32,

    // Pushes. Impulses are velocity added at the centre, falling off to nothing at radius (pixels); negative
    // pushes the water down.
    pub land_impulse: f32,
    pub land_radius: f32,
    pub hop_impulse: f32,
    pub hop_radius: f32,
    pub drown_impulse: f32,
    pub drown_radius: f32,
    // Log wakes: velocity per pixel the log moved, added just ahead of a log group and taken away behind it.
    pub log_push: f32,
    // Turbulence behind each log group: per tick, the chance per pixel row of a small ripple dropped up to
    // wake_spread pixels behind it, and its impulse.
    pub wake_chance: f32,
    pub wake_spread: f32,
    pub wake_impulse: f32,

    // Drawing (water.fs): the slope towards the upper left (light) above crest_threshold draws crest_color,
    // below -trough_threshold trough_color; height above foam_threshold draws foam_color.
    pub crest_threshold: f32,
    pub trough_threshold: f32,
    pub foam_threshold: f32,
    // Each blended over the water at its opacity, so the checker shows through.
    pub crest_color: ConfigColor,
    pub crest_opacity: f32,
    pub trough_color: ConfigColor,
    pub trough_opacity: f32,
    pub foam_color: ConfigColor,
    pub foam_opacity: f32,
    // Shows the raw heights instead (red up, blue down).
    pub debug_view: bool,
    // Pixels the riverbed's checker and the reflection band shift per unit of slope.
    pub bed_refraction: f32,
    pub reflection_refraction: f32,

    // Droplets thrown up by splashes: how many, sideways speed (pixels per tick), upward speed, gravity, and the
    // impulse each makes where it lands.
    pub land_droplets: i32,
    pub drown_droplets: i32,
    pub droplet_speed: FroggyGenArgs,
    pub droplet_up: FroggyGenArgs,
    pub droplet_gravity: f32,
    pub droplet_impulse: f32,
    pub droplet_color: ConfigColor,
}

pub static mut g_water_config: MaybeUninit<WaterConfig> = MaybeUninit::uninit();

pub fn water_config() -> &'static WaterConfig {
    unsafe { g_water_config.assume_init_ref() }
}

pub const GRID_W: usize = 160;
// Rows of 8 pixels, from the row above the screen to past its bottom (water_blocks looks 22 rows down).
pub const GRID_ROWS: i32 = 24;
const GRID_H: usize = GRID_ROWS as usize * 8;

// The bottom of the level: rows from here down are never water (and the map must not be asked for them).
const LEVEL_BOTTOM_ROW: i32 = 20;

// A player as the water saw them last tick.
struct SeenPlayer {
    entity_id: i32,
    moving: bool,
    created_corpse: bool,
    // Where the current (or last) hop started, in tiles, and whether its push-off has been decided.
    hop_from: V2,
    departure_done: bool,
}

// What a row is to stand on, for telling when a hop gets on or off something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Land,
    River,
    Raft,
}

struct Droplet {
    pos: V2,
    vel: V2,
    // Height above the water, and its speed.
    z: f32,
    vz: f32,
}

pub struct Water {
    shader: WaterShader,
    texture: raylib_sys::Texture2D,

    round_id: u8,
    // World row of grid row 0.
    top_row: i32,
    // Per grid row of 8 pixels: is it water.
    water_rows: [bool; GRID_ROWS as usize],
    height: Vec<f32>,
    velocity: Vec<f32>,

    // Whether water_rows is up to date for round_id and top_row.
    water_rows_valid: bool,
    seen_players: Vec<SeenPlayer>,
    // Last tick's logs (x in tiles, row), in the map's order, to tell how far each moved.
    prev_logs: Vec<(f64, i32)>,
    prev_raft_pos: Option<f32>,
    droplets: Vec<Droplet>,
    // This tick's splashes from players (getting on or off, drowning), for river life to react to.
    splashes: Vec<V2>,
    // This tick's current per river row (world row, pixels per tick), from its logs.
    row_flows: Vec<(i32, f32)>,
    t: i32,
}

impl Water {
    pub fn load() -> Self {
        let mut zeros = vec![0.0f32; GRID_W * GRID_H];
        let image = raylib_sys::Image {
            data: zeros.as_mut_ptr() as *mut std::ffi::c_void,
            width: GRID_W as i32,
            height: GRID_H as i32,
            mipmaps: 1,
            format: raylib_sys::PixelFormat::PIXELFORMAT_UNCOMPRESSED_R32 as i32,
        };
        // LoadTextureFromImage copies the pixels, so the image can point at the Vec.
        let texture = unsafe { raylib_sys::LoadTextureFromImage(image) };

        Self {
            shader: WaterShader::load(),
            texture,
            round_id: u8::MAX,
            top_row: 0,
            water_rows: [false; GRID_ROWS as usize],
            height: vec![0.0; GRID_W * GRID_H],
            velocity: vec![0.0; GRID_W * GRID_H],
            water_rows_valid: false,
            seen_players: Vec::new(),
            prev_logs: Vec::new(),
            prev_raft_pos: None,
            droplets: Vec::new(),
            splashes: Vec::new(),
            row_flows: Vec::new(),
            t: 0,
        }
    }

    // Once per tick after the players, logs and camera: follow the camera, push the water, step it. logs is
    // this tick's map.get_lillipads.
    pub fn tick(&mut self, map: &Map, round_id: u8, fst: &CrossyRulesetFST, screen_y: i32, players: &[PlayerLocal], logs: &[ObstaclePublic]) {
        let cfg = water_config();
        self.t += 1;
        self.splashes.clear();
        self.row_flows.clear();

        if round_id != self.round_id {
            self.round_id = round_id;
            self.clear();
            self.water_rows_valid = false;
        }

        if self.scroll_to(screen_y - 1) {
            self.water_rows_valid = false;
        }

        // Rows don't change once generated, so only look again when the grid moves.
        if !self.water_rows_valid {
            for r in 0..GRID_ROWS {
                let row = self.top_row + r;
                self.water_rows[r as usize] = row < LEVEL_BOTTOM_ROW && crate::reflection::is_water(&map.get_row(round_id, row).row_type);
            }
            self.water_rows_valid = true;
        }

        if !cfg.enabled {
            self.prev_raft_pos = None;
            self.prev_logs.clear();
            return;
        }

        self.push_players(map, round_id, fst, players);
        self.push_logs(fst, logs);
        self.tick_droplets();

        for _ in 0..cfg.steps_per_tick.clamp(0, 8) {
            self.step();
        }
    }

    fn clear(&mut self) {
        self.height.fill(0.0);
        self.velocity.fill(0.0);
        self.droplets.clear();
        self.prev_raft_pos = None;
        self.prev_logs.clear();
    }

    // Moves the grid so row 0 is world row top_row, keeping what's still on it; new rows start flat. Whether
    // it moved.
    fn scroll_to(&mut self, top_row: i32) -> bool {
        let shift = top_row - self.top_row;
        self.top_row = top_row;
        if shift == 0 {
            return false;
        }

        if shift.abs() >= GRID_ROWS {
            self.height.fill(0.0);
            self.velocity.fill(0.0);
            return true;
        }

        // New grid pixel row y was old pixel row y + shift * 8.
        let row_len = GRID_W;
        let shift_px = shift as isize * 8;
        let mut new_height = vec![0.0; GRID_W * GRID_H];
        let mut new_velocity = vec![0.0; GRID_W * GRID_H];
        for y in 0..GRID_H as isize {
            let old_y = y + shift_px;
            if old_y < 0 || old_y >= GRID_H as isize {
                continue;
            }
            let dst = y as usize * row_len;
            let src = old_y as usize * row_len;
            new_height[dst..dst + row_len].copy_from_slice(&self.height[src..src + row_len]);
            new_velocity[dst..dst + row_len].copy_from_slice(&self.velocity[src..src + row_len]);
        }
        self.height = new_height;
        self.velocity = new_velocity;
        true
    }

    // Is world pixel (x, y) on water in the grid. The grid cell index if so.
    fn water_cell(&self, x: f32, y: f32) -> Option<usize> {
        let gx = x.floor() as i32;
        let gy = (y.floor() as i32) - self.top_row * 8;
        if gx < 0 || gx >= GRID_W as i32 || gy < 0 || gy >= GRID_H as i32 {
            return None;
        }
        if !self.water_rows[(gy / 8) as usize] {
            return None;
        }
        Some(gy as usize * GRID_W + gx as usize)
    }

    pub fn round_id(&self) -> u8 {
        self.round_id
    }

    // World row of the grid's first row; the grid covers GRID_ROWS rows from it.
    pub fn top_row(&self) -> i32 {
        self.top_row
    }

    pub fn is_water_row(&self, row: i32) -> bool {
        let r = row - self.top_row;
        r >= 0 && r < GRID_ROWS && self.water_rows[r as usize]
    }

    pub fn is_water_px(&self, x: f32, y: f32) -> bool {
        self.water_cell(x, y).is_some()
    }

    pub fn splashes(&self) -> &[V2] {
        &self.splashes
    }

    // The current along a river row this tick (pixels per tick, + is right), from its logs. 0 if none moved.
    pub fn row_flow(&self, row: i32) -> f32 {
        for &(r, flow) in self.row_flows.iter() {
            if r == row {
                return flow;
            }
        }
        0.0
    }

    // Adds velocity round a world pixel position, falling off linearly to nothing at radius.
    pub fn impulse(&mut self, center: V2, amount: f32, radius: f32) {
        let r = radius.max(0.5);
        let ri = r.ceil() as i32;
        for dy in -ri..=ri {
            for dx in -ri..=ri {
                let d = ((dx * dx + dy * dy) as f32).sqrt();
                if d > r {
                    continue;
                }
                if let Some(i) = self.water_cell(center.x + dx as f32, center.y + dy as f32) {
                    self.velocity[i] += amount * (1.0 - d / r);
                }
            }
        }
    }

    fn row_kind(&self, row: i32, in_lobby: bool) -> RowKind {
        let r = row - self.top_row;
        if r < 0 || r >= GRID_ROWS || !self.water_rows[r as usize] {
            return RowKind::Land;
        }
        // Lobby water is all the raft, which is one thing to stand on across its rows.
        if in_lobby { RowKind::Raft } else { RowKind::River }
    }

    // Whether a hop from from_row to to_row gets on or off something floating (so splashes): between land and
    // water, or between river rows (each has its own logs). Sideways along a log, or round the raft, doesn't.
    fn changes_footing(&self, from_row: i32, to_row: i32, in_lobby: bool) -> bool {
        let from = self.row_kind(from_row, in_lobby);
        let to = self.row_kind(to_row, in_lobby);
        if from != to {
            return true;
        }
        from == RowKind::River && from_row != to_row
    }

    // Getting on or off a log or the raft, and drowning, found by comparing players with last tick.
    fn push_players(&mut self, map: &Map, round_id: u8, fst: &CrossyRulesetFST, players: &[PlayerLocal]) {
        let cfg = water_config();
        let in_lobby = matches!(fst, CrossyRulesetFST::Lobby { .. });
        let mut seen = Vec::with_capacity(players.len());
        for player in players.iter() {
            let mut was_moving = player.moving;
            let mut had_corpse = player.created_corpse;
            let mut hop_from = player.pos;
            let mut departure_done = true;
            for prev in self.seen_players.iter() {
                if prev.entity_id == player.entity_id {
                    was_moving = prev.moving;
                    had_corpse = prev.created_corpse;
                    hop_from = prev.hop_from;
                    departure_done = prev.departure_done;
                }
            }

            // A hop starts from where the player stood.
            if player.moving && !was_moving {
                hop_from = player.pos;
                departure_done = false;
            }

            let center = player.pos * 8.0 + V2::new(4.0, 4.0);
            let rand = FroggyRand::from_hash((player.entity_id, self.t));
            let from_row = hop_from.y.round() as i32;

            if player.created_corpse && !had_corpse {
                let row = player.pos.y.round() as i32;
                if row < LEVEL_BOTTOM_ROW && crate::reflection::is_water(&map.get_row(round_id, row).row_type) {
                    self.impulse(center, cfg.drown_impulse, cfg.drown_radius);
                    self.splashes.push(center);
                    self.throw_droplets(rand, center, cfg.drown_droplets);
                }
                seen.push(SeenPlayer { entity_id: player.entity_id, moving: player.moving, created_corpse: player.created_corpse, hop_from, departure_done: true });
                continue;
            }

            if player.created_corpse || !player.is_drawn() {
                seen.push(SeenPlayer { entity_id: player.entity_id, moving: player.moving, created_corpse: player.created_corpse, hop_from, departure_done: true });
                continue;
            }

            // Pushing off: once the hop has visibly left its tile, which way it's going is known (hops are a tile).
            if player.moving && !departure_done {
                let delta = player.pos - hop_from;
                if delta.x.abs() > 0.05 || delta.y.abs() > 0.05 {
                    departure_done = true;
                    let mut to_row = from_row;
                    if delta.y > 0.05 {
                        to_row += 1;
                    }
                    if delta.y < -0.05 {
                        to_row -= 1;
                    }
                    let from_center = hop_from * 8.0 + V2::new(4.0, 4.0);
                    if self.row_kind(from_row, in_lobby) != RowKind::Land && self.changes_footing(from_row, to_row, in_lobby) {
                        self.impulse(from_center, cfg.hop_impulse, cfg.hop_radius);
                        self.splashes.push(from_center);
                    }
                }
            }

            // Landing.
            if was_moving && !player.moving {
                let to_row = player.pos.y.round() as i32;
                if self.water_cell(center.x, center.y).is_some() && self.changes_footing(from_row, to_row, in_lobby) {
                    self.impulse(center, cfg.land_impulse, cfg.land_radius);
                    self.splashes.push(center);
                    self.throw_droplets(rand, center, cfg.land_droplets);
                }
            }

            seen.push(SeenPlayer { entity_id: player.entity_id, moving: player.moving, created_corpse: player.created_corpse, hop_from, departure_done });
        }
        self.seen_players = seen;
    }

    // Wakes: water piles up ahead of each log group and drops away behind it, in proportion to how far it moved.
    fn push_logs(&mut self, fst: &CrossyRulesetFST, logs_now: &[ObstaclePublic]) {
        let cfg = water_config();

        // Each log is a tile at (x, row) in tiles; where it was last tick gives its movement. The map keeps logs
        // in the same order, but rivers can be added as rows generate, so only trust a match in the same row
        // that moved less than a tile (more is wrapping round the row).
        let mut logs: Vec<(f32, i32, f32)> = Vec::new();
        for (i, log) in logs_now.iter().enumerate() {
            let mut dx = 0.0;
            if let Some(prev) = self.prev_logs.get(i) {
                if prev.1 == log.1 && (log.0 - prev.0).abs() < 1.0 {
                    dx = (log.0 - prev.0) as f32;
                }
            }
            logs.push((log.0 as f32, log.1, dx));
        }
        self.prev_logs.clear();
        for log in logs_now.iter() {
            self.prev_logs.push((log.0, log.1));
        }

        // Each row's current: how far its logs moved.
        for &(_, row, dx) in logs.iter() {
            if dx != 0.0 && self.row_flow(row) == 0.0 {
                self.row_flows.push((row, dx * 8.0));
            }
        }

        // The lobby raft: four logs in each LobbyRiver row.
        if let CrossyRulesetFST::Lobby { raft_pos, .. } = fst {
            let dx = match self.prev_raft_pos {
                Some(prev) => *raft_pos - prev,
                None => 0.0,
            };
            self.prev_raft_pos = Some(*raft_pos);
            for r in 0..GRID_ROWS {
                // Lobby water is all LobbyRiver.
                if self.water_rows[r as usize] {
                    for i in 0..4 {
                        logs.push((*raft_pos + i as f32, self.top_row + r, dx));
                    }
                }
            }
        }
        else {
            self.prev_raft_pos = None;
        }

        for &(x, row, dx) in logs.iter() {
            if dx == 0.0 {
                continue;
            }
            let dir = dx.signum();
            let mut front = true;
            let mut back = true;
            for &(other_x, other_row, _) in logs.iter() {
                if other_row != row {
                    continue;
                }
                let gap = (other_x - x) * dir;
                if (gap - 1.0).abs() < 0.25 {
                    front = false;
                }
                if (gap + 1.0).abs() < 0.25 {
                    back = false;
                }
            }

            let push = cfg.log_push * (dx * 8.0).abs();
            let left_px = x * 8.0;
            // Centres of the pixel just ahead of and just behind the log.
            let ahead_x = if dir > 0.0 { left_px + 8.5 } else { left_px - 0.5 };
            let behind_x = if dir > 0.0 { left_px - 0.5 } else { left_px + 8.5 };
            // Strongest mid-row, tapering to nothing at the row's edges, so the wake curves rather than
            // leaving straight stripes.
            for py in 0..8 {
                let y = (row * 8 + py) as f32;
                let taper = ((py as f32 + 0.5) / 8.0 * std::f32::consts::PI).sin();
                if front {
                    self.push_between_columns(ahead_x, y, push * taper);
                }
                if back {
                    self.push_between_columns(behind_x, y, -push * taper);

                    let rand = FroggyRand::from_hash((self.t, row, py, (x * 8.0).floor() as i32));
                    if rand.gen_unit("wake") < cfg.wake_chance {
                        let back_dist = rand.gen_unit("dist") * cfg.wake_spread.max(0.0);
                        let wake_x = behind_x - dir * back_dist;
                        self.impulse(V2::new(wake_x, y), cfg.wake_impulse, 1.5);
                    }
                }
            }
        }
    }

    // Adds velocity at a sub-pixel x, split between the two nearest columns, so a slowly moving log pushes
    // smoothly instead of jumping a column at a time (which sends out flat waves that read as streaks).
    fn push_between_columns(&mut self, x: f32, y: f32, amount: f32) {
        let x = x - 0.5;
        let x0 = x.floor();
        let frac = x - x0;
        if let Some(i) = self.water_cell(x0, y) {
            self.velocity[i] += amount * (1.0 - frac);
        }
        if let Some(i) = self.water_cell(x0 + 1.0, y) {
            self.velocity[i] += amount * frac;
        }
    }

    fn throw_droplets(&mut self, rand: FroggyRand, center: V2, count: i32) {
        let cfg = water_config();
        for i in 0..count.max(0) {
            let rand = rand.subrand(i);
            let angle = rand.gen_unit("angle") * std::f32::consts::TAU;
            let speed = rand.gen_args("speed", cfg.droplet_speed);
            self.droplets.push(Droplet {
                pos: center,
                vel: V2::norm_from_angle(angle) * speed,
                z: 0.0,
                vz: rand.gen_args("up", cfg.droplet_up),
            });
        }
    }

    fn tick_droplets(&mut self) {
        let cfg = water_config();
        let mut landed = Vec::new();
        let mut flying = Vec::with_capacity(self.droplets.len());
        for mut droplet in self.droplets.drain(..) {
            droplet.pos += droplet.vel;
            droplet.z += droplet.vz;
            droplet.vz -= cfg.droplet_gravity;
            if droplet.z <= 0.0 && droplet.vz < 0.0 {
                landed.push(droplet.pos);
            }
            else {
                flying.push(droplet);
            }
        }
        self.droplets = flying;
        for pos in landed {
            self.impulse(pos, cfg.droplet_impulse, 1.5);
        }
    }

    // One damped wave step over the water rows. Land rows and the screen edges are walls (no slope across them).
    fn step(&mut self) {
        let cfg = water_config();
        let c = cfg.wave_speed.clamp(0.0, 0.49);
        let damping = cfg.damping.clamp(0.0, 1.0);
        let restore = cfg.restore.clamp(0.0, 1.0);
        let w = GRID_W;

        for gy in 0..GRID_H {
            let row = gy / 8;
            if !self.water_rows[row] {
                continue;
            }
            let up_is_water = gy > 0 && self.water_rows[(gy - 1) / 8];
            let down_is_water = gy + 1 < GRID_H && self.water_rows[(gy + 1) / 8];
            for gx in 0..w {
                let i = gy * w + gx;
                let h = self.height[i];
                let left = if gx > 0 { self.height[i - 1] } else { h };
                let right = if gx + 1 < w { self.height[i + 1] } else { h };
                let up = if up_is_water { self.height[i - w] } else { h };
                let down = if down_is_water { self.height[i + w] } else { h };
                let v = (self.velocity[i] + c * (left + right + up + down - 4.0 * h) - restore * h) * damping;
                self.velocity[i] = v;
            }
        }

        for gy in 0..GRID_H {
            if !self.water_rows[gy / 8] {
                continue;
            }
            let start = gy * w;
            for i in start..start + w {
                self.height[i] += self.velocity[i];
            }
        }
    }

    // Copies the heights to the texture the passes read. Once per drawn frame, before draw_bed.
    pub fn upload(&self) {
        unsafe {
            raylib_sys::UpdateTexture(self.texture, self.height.as_ptr().cast());
        }
    }

    // The riverbed seen through the ripples, over the ground and before the reflection band. Inside the main
    // pass's BeginMode2D.
    pub fn draw_bed(&self, blocks: &[WaterBlock]) {
        self.draw_pass(blocks, WaterPass::Bed);
    }

    // Crests, troughs and foam, after the reflection band and before the logs and players. Inside BeginMode2D.
    pub fn draw_surface(&self, blocks: &[WaterBlock]) {
        self.draw_pass(blocks, WaterPass::Surface);
    }

    fn draw_pass(&self, blocks: &[WaterBlock], pass: WaterPass) {
        let cfg = water_config();
        if !cfg.enabled || blocks.is_empty() {
            return;
        }

        let grid_top_px = (self.top_row * 8) as f32;
        for block in blocks {
            let src_y = (block.top - grid_top_px).max(0.0);
            let src_h = block.height.min(GRID_H as f32 - src_y);
            if src_h <= 0.0 {
                continue;
            }
            self.shader.draw_block(self.texture, src_y, src_h, block.top, grid_top_px, pass);
        }
    }

    // What the reflection band needs to bend with the ripples. camera_target is the main pass camera's target
    // (screen pixel (0, 0) in the world).
    pub fn ripples(&self, camera_target: V2) -> Option<WaterRipples> {
        let cfg = water_config();
        if !cfg.enabled {
            return None;
        }
        Some(WaterRipples {
            texture: self.texture,
            origin: V2::new(0.0, (self.top_row * 8) as f32) - camera_target,
            size: V2::new(GRID_W as f32, GRID_H as f32),
            refraction: cfg.reflection_refraction,
        })
    }

    // Droplets in the air, after the entities.
    pub fn draw_droplets(&self) {
        let cfg = water_config();
        if !cfg.enabled {
            return;
        }
        for droplet in self.droplets.iter() {
            unsafe {
                raylib_sys::DrawPixel(droplet.pos.x.floor() as i32, (droplet.pos.y - droplet.z).floor() as i32, *cfg.droplet_color);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WaterPass {
    Bed,
    Surface,
}

struct WaterShader {
    shader: raylib_sys::Shader,
    loc_mode: i32,
    loc_refraction: i32,
    loc_river_color_0: i32,
    loc_river_color_1: i32,
    loc_grid_top_y: i32,
    loc_texel: i32,
    loc_uv_min_y: i32,
    loc_uv_max_y: i32,
    loc_crest_threshold: i32,
    loc_trough_threshold: i32,
    loc_foam_threshold: i32,
    loc_crest_color: i32,
    loc_trough_color: i32,
    loc_foam_color: i32,
    loc_debug_view: i32,
}

impl WaterShader {
    fn load() -> Self {
        let path = format!("{}/shaders/water.fs", crate::resource_dir());
        let shader = unsafe { raylib_sys::LoadShader(std::ptr::null(), c_str_leaky(&path)) };
        if shader.id == unsafe { raylib_sys::rlGetShaderIdDefault() } || shader.locs.is_null() {
            err!("Could not load water shader {}", path);
        }

        Self {
            shader,
            loc_mode: location(shader, "mode"),
            loc_refraction: location(shader, "refraction"),
            loc_river_color_0: location(shader, "riverColor0"),
            loc_river_color_1: location(shader, "riverColor1"),
            loc_grid_top_y: location(shader, "gridTopY"),
            loc_texel: location(shader, "texel"),
            loc_uv_min_y: location(shader, "uvMinY"),
            loc_uv_max_y: location(shader, "uvMaxY"),
            loc_crest_threshold: location(shader, "crestThreshold"),
            loc_trough_threshold: location(shader, "troughThreshold"),
            loc_foam_threshold: location(shader, "foamThreshold"),
            loc_crest_color: location(shader, "crestColor"),
            loc_trough_color: location(shader, "troughColor"),
            loc_foam_color: location(shader, "foamColor"),
            loc_debug_view: location(shader, "debugView"),
        }
    }

    // Draws grid rows src_y .. src_y + src_h (pixels) at world y dest_y, full width. grid_top_y is the world y of
    // the grid's first row.
    fn draw_block(&self, texture: raylib_sys::Texture2D, src_y: f32, src_h: f32, dest_y: f32, grid_top_y: f32, pass: WaterPass) {
        let cfg = water_config();
        let colors = crate::client::row_colors_config();
        set_int(self.shader, self.loc_mode, if pass == WaterPass::Bed { 0 } else { 1 });
        set_float(self.shader, self.loc_refraction, cfg.bed_refraction);
        set_color(self.shader, self.loc_river_color_0, *colors.river_0);
        set_color(self.shader, self.loc_river_color_1, *colors.river_1);
        set_float(self.shader, self.loc_grid_top_y, grid_top_y);
        let tex_h = texture.height as f32;
        // Neighbour samples clamp to the block, so its edges (banks) have no slope.
        let uv_min_y = (src_y + 0.5) / tex_h;
        let uv_max_y = (src_y + src_h - 0.5) / tex_h;

        set_vec2(self.shader, self.loc_texel, 1.0 / texture.width as f32, 1.0 / tex_h);
        set_float(self.shader, self.loc_uv_min_y, uv_min_y);
        set_float(self.shader, self.loc_uv_max_y, uv_max_y);
        set_float(self.shader, self.loc_crest_threshold, cfg.crest_threshold);
        set_float(self.shader, self.loc_trough_threshold, cfg.trough_threshold);
        set_float(self.shader, self.loc_foam_threshold, cfg.foam_threshold);
        set_color(self.shader, self.loc_crest_color, crate::sprites::with_opacity(*cfg.crest_color, cfg.crest_opacity));
        set_color(self.shader, self.loc_trough_color, crate::sprites::with_opacity(*cfg.trough_color, cfg.trough_opacity));
        set_color(self.shader, self.loc_foam_color, crate::sprites::with_opacity(*cfg.foam_color, cfg.foam_opacity));
        set_int(self.shader, self.loc_debug_view, if cfg.debug_view { 1 } else { 0 });

        unsafe {
            raylib_sys::BeginShaderMode(self.shader);
            raylib_sys::DrawTexturePro(
                texture,
                raylib_sys::Rectangle { x: 0.0, y: src_y, width: GRID_W as f32, height: src_h },
                raylib_sys::Rectangle { x: 0.0, y: dest_y, width: GRID_W as f32, height: src_h },
                raylib_sys::Vector2 { x: 0.0, y: 0.0 },
                0.0,
                raylib_sys::Color { r: 255, g: 255, b: 255, a: 255 });
            raylib_sys::EndShaderMode();
        }
    }
}

fn location(shader: raylib_sys::Shader, name: &str) -> i32 {
    let loc = unsafe { raylib_sys::GetShaderLocation(shader, c_str_leaky(name)) };
    if loc == -1 {
        err!("Could not find '{}' in the water shader", name);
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

fn set_color(shader: raylib_sys::Shader, loc: i32, col: raylib_sys::Color) {
    let values = [col.r as f32 / 255.0, col.g as f32 / 255.0, col.b as f32 / 255.0, col.a as f32 / 255.0];
    unsafe {
        raylib_sys::SetShaderValue(shader, loc, values.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC4 as i32);
    }
}
