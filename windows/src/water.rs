// River water: a height grid over the river rows on screen, stepped as a damped wave each tick, and how the river
// is drawn from it (resources/shaders/water.fs):
// - underwater: Client::draw_underwater_prepass draws what's below the surface (the river's checker, the fish)
//   into the underwater target; the underwater pass draws it into the river shifted sideways by the reflection
//   band's wobble plus the water's slope, and darker towards the middle for depth.
// - surface, after the reflection band (which bends with the slope too, mirror.fs): darker patches drifting with
//   the river's current (its rows' average) and pushed by the ripples, and crests, troughs and foam.
// Getting on or off a log or the raft and drowning push the water, and the leading and trailing edges of moving
// logs make wakes.

use std::mem::MaybeUninit;

use crossy_multi_core::{crossy_ruleset::CrossyRulesetFST, map::{obstacle_row::ObstaclePublic, Map}, math::V2, player::PlayState};
use fields_iter::FieldsInspect;
use froggy_rand::FroggyRand;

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

    // Depth: the underwater layer blends towards depth_color the further it is from a bank, by up to depth_fade
    // at depth_px pixels from the nearest bank (so narrow rivers stay shallow), in depth_steps bands (0 smooth).
    pub depth_color: ConfigColor,
    pub depth_fade: f32,
    pub depth_px: f32,
    pub depth_steps: i32,
    // The submerged part of each floating log, in the underwater layer: the log's shape tinted (multiplied) by
    // underlog_tint at underlog_opacity, underlog_px lower than the log.
    pub underlog_tint: ConfigColor,
    pub underlog_opacity: f32,
    pub underlog_px: f32,
    // The far (top) bank's face: bank_wall_px opaque rows at the top of each river, with the water's surface and
    // everything under it bank_wall_px lower, below them. 0 turns it off.
    pub bank_wall_px: f32,
    pub bank_wall_color: ConfigColor,
    // The far (top) bank's shadow on the water and anything floating there (Client::draw_floating):
    // bank_shadow_px rows under its face, strongest (bank_shadow_opacity) against it. The near (bottom) bank's shallow edge: shallow_px lighter rows above it.
    pub bank_shadow_color: ConfigColor,
    pub bank_shadow_px: f32,
    pub bank_shadow_opacity: f32,
    pub shallow_color: ConfigColor,
    pub shallow_px: f32,
    pub shallow_opacity: f32,

    // Patches: darker areas drifting with the river's current (patch_drift times its rows' average), pushed by the ripples
    // (patch_ripple pixels per unit of slope), patch_scale pixels across, changing shape at patch_morph pixels a
    // tick. Noise above patch_threshold draws patch_color.
    pub patch_scale: f32,
    pub patch_threshold: f32,
    pub patch_drift: f32,
    pub patch_ripple: f32,
    pub patch_morph: f32,
    pub patch_color: ConfigColor,
    pub patch_opacity: f32,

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
    // Pixels the underwater layer and the reflection band shift per unit of slope.
    pub underwater_refraction: f32,
    pub reflection_refraction: f32,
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
    // Out of the round (died).
    out: bool,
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

pub struct Water {
    shader: WaterShader,
    texture: raylib_sys::Texture2D,
    // What's below the surface, drawn by Client::draw_underwater_prepass. Framebuffer sized.
    underwater: raylib_sys::RenderTexture2D,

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
    // How far each grid row's water has drifted (pixels), for the patches. Every row of a river (a run of water
    // rows) has its river's drift; None for land, and for a river row that hasn't been given one yet.
    row_drift: [Option<f32>; GRID_ROWS as usize],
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
            underwater: unsafe { raylib_sys::LoadRenderTexture(160, 160) },
            round_id: u8::MAX,
            top_row: 0,
            water_rows: [false; GRID_ROWS as usize],
            height: vec![0.0; GRID_W * GRID_H],
            velocity: vec![0.0; GRID_W * GRID_H],
            water_rows_valid: false,
            seen_players: Vec::new(),
            prev_logs: Vec::new(),
            prev_raft_pos: None,
            row_drift: [None; GRID_ROWS as usize],
            splashes: Vec::new(),
            row_flows: Vec::new(),
            t: 0,
        }
    }

    // For a new game (goto, restart): forget the old map's water and its state.
    pub fn reset(&mut self) {
        self.round_id = u8::MAX;
        self.top_row = 0;
        self.water_rows = [false; GRID_ROWS as usize];
        self.water_rows_valid = false;
        self.clear();
        self.seen_players.clear();
        self.splashes.clear();
        self.row_flows.clear();
        self.t = 0;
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

        self.drift_patches();

        for _ in 0..cfg.steps_per_tick.clamp(0, 8) {
            self.step();
        }
    }

    // Each river (a run of water rows) drifts as a whole, at the average of its rows' currents times patch_drift,
    // so rows whose logs move at different speeds don't tear the patches apart. A row new to a river takes the
    // river's drift so far.
    fn drift_patches(&mut self) {
        let cfg = water_config();
        let mut r = 0;
        while r < GRID_ROWS as usize {
            if !self.water_rows[r] {
                self.row_drift[r] = None;
                r += 1;
                continue;
            }

            let start = r;
            while r < GRID_ROWS as usize && self.water_rows[r] {
                r += 1;
            }

            let mut flow_sum = 0.0;
            let mut drift = None;
            for i in start..r {
                flow_sum += self.row_flow(self.top_row + i as i32);
                if drift.is_none() {
                    drift = self.row_drift[i];
                }
            }
            let average = flow_sum / (r - start) as f32;
            let drift = drift.unwrap_or(0.0) + average * cfg.patch_drift;
            for i in start..r {
                self.row_drift[i] = Some(drift);
            }
        }
    }

    fn clear(&mut self) {
        self.height.fill(0.0);
        self.velocity.fill(0.0);
        self.row_drift = [None; GRID_ROWS as usize];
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
            self.row_drift = [None; GRID_ROWS as usize];
            return true;
        }

        let mut new_drift = [None; GRID_ROWS as usize];
        for r in 0..GRID_ROWS {
            let old = r + shift;
            if old >= 0 && old < GRID_ROWS {
                new_drift[r as usize] = self.row_drift[old as usize];
            }
        }
        self.row_drift = new_drift;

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

    // Rows the far bank's face covers at the top of each river; the surface and what's under it sit this much lower.
    pub fn wall_px(&self) -> f32 {
        water_config().bank_wall_px.max(0.0).floor()
    }

    // On the surface, below the far bank's face: where striders and leaves can be.
    pub fn is_surface_px(&self, x: f32, y: f32) -> bool {
        self.is_water_px(x, y) && self.is_water_px(x, y - self.wall_px())
    }

    // Under the surface, somewhere that shows: the underwater layer draws wall_px lower, so y + wall_px must still
    // be river. Where fish can be.
    pub fn is_under_px(&self, x: f32, y: f32) -> bool {
        self.is_water_px(x, y) && self.is_water_px(x, y + self.wall_px())
    }

    // The rivers as their surface: each block below the far bank's face. For the reflection band and the surface
    // pass.
    pub fn surface_blocks(&self, blocks: &[WaterBlock]) -> Vec<WaterBlock> {
        let wall = self.wall_px();
        let mut out = Vec::with_capacity(blocks.len());
        for block in blocks.iter() {
            if block.height > wall {
                out.push(WaterBlock { top: block.top + wall, height: block.height - wall });
            }
        }
        out
    }

    pub fn splashes(&self) -> &[V2] {
        &self.splashes
    }

    // The water's slope at a world pixel (height per pixel, pointing uphill), from its neighbours; banks count as
    // level with the cell. Zero off the water. Water is pushed downhill, so -slope is the way it's moving.
    pub fn slope_at(&self, x: f32, y: f32) -> V2 {
        let Some(i) = self.water_cell(x, y) else {
            return V2::default();
        };
        let h = self.height[i];
        let mut sample = [h; 4];
        let offsets = [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)];
        for (k, (dx, dy)) in offsets.iter().enumerate() {
            if let Some(j) = self.water_cell(x + dx, y + dy) {
                sample[k] = self.height[j];
            }
        }
        V2::new((sample[1] - sample[0]) * 0.5, (sample[3] - sample[2]) * 0.5)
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
            let out = player.play == PlayState::Out;
            let mut was_out = out;
            let mut hop_from = player.pos;
            let mut departure_done = true;
            for prev in self.seen_players.iter() {
                if prev.entity_id == player.entity_id {
                    was_moving = prev.moving;
                    was_out = prev.out;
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
            let from_row = hop_from.y.round() as i32;

            if out && !was_out {
                let row = player.pos.y.round() as i32;
                if row < LEVEL_BOTTOM_ROW && crate::reflection::is_water(&map.get_row(round_id, row).row_type) {
                    self.impulse(center, cfg.drown_impulse, cfg.drown_radius);
                    self.splashes.push(center);
                }
                seen.push(SeenPlayer { entity_id: player.entity_id, moving: player.moving, out, hop_from, departure_done: true });
                continue;
            }

            if !player.is_drawn() {
                seen.push(SeenPlayer { entity_id: player.entity_id, moving: player.moving, out, hop_from, departure_done: true });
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
                }
            }

            seen.push(SeenPlayer { entity_id: player.entity_id, moving: player.moving, out, hop_from, departure_done });
        }
        self.seen_players = seen;
    }

    // Wakes: water piles up ahead of each log group and drops away behind it, in proportion to how far it moved.
    fn push_logs(&mut self, fst: &CrossyRulesetFST, logs_now: &[ObstaclePublic]) {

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

        // Each log only needs comparing with the logs in its own row (for whether it leads or trails its group), so
        // take the logs a row at a time. The map gives them river by river, so a row's are already together; the
        // sort (stable, so a no-op then) makes sure.
        logs.sort_by_key(log_row);
        let mut run_start = 0;
        while run_start < logs.len() {
            let row = logs[run_start].1;
            let mut run_end = run_start + 1;
            while run_end < logs.len() && logs[run_end].1 == row {
                run_end += 1;
            }
            self.push_row_logs(&logs[run_start..run_end]);
            run_start = run_end;
        }
    }

    // Wakes for one row's logs (row_logs: (x in tiles, row, dx), all in the same row).
    fn push_row_logs(&mut self, row_logs: &[(f32, i32, f32)]) {
        let cfg = water_config();
        for &(x, row, dx) in row_logs.iter() {
            if dx == 0.0 {
                continue;
            }
            let dir = dx.signum();
            let mut front = true;
            let mut back = true;
            for &(other_x, _, _) in row_logs.iter() {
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

    // Copies the heights to the texture the passes read. Once per drawn frame, before draw_underwater.
    pub fn upload(&self) {
        unsafe {
            raylib_sys::UpdateTexture(self.texture, self.height.as_ptr().cast());
        }
    }

    // Where Client::draw_underwater_prepass draws what's below the surface.
    pub fn underwater_target(&self) -> raylib_sys::RenderTexture2D {
        self.underwater
    }

    // The underwater layer seen through the surface, over the ground and before the reflection band. Inside the
    // main pass's BeginMode2D. time is the reflection band's (VisualEffects::t).
    pub fn draw_underwater(&self, blocks: &[WaterBlock], time: f32) {
        self.draw_pass(blocks, WaterPass::Underwater, time);
    }

    // Patches, crests, troughs and foam, after the reflection band and before the logs and players. Inside
    // BeginMode2D.
    pub fn draw_surface(&self, blocks: &[WaterBlock], time: f32) {
        self.draw_pass(blocks, WaterPass::Surface, time);
    }

    fn draw_pass(&self, blocks: &[WaterBlock], pass: WaterPass, time: f32) {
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
            self.shader.draw_block(self, src_y, src_h, *block, grid_top_px, pass, time);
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WaterPass {
    Underwater,
    Surface,
}

struct WaterShader {
    shader: raylib_sys::Shader,
    loc_mode: i32,
    loc_texel: i32,
    loc_uv_min_y: i32,
    loc_uv_max_y: i32,
    loc_grid_top_y: i32,
    loc_debug_view: i32,

    loc_underwater: i32,
    loc_framebuffer_size: i32,
    loc_block_top_y: i32,
    loc_block_height: i32,
    loc_ripple_amp: i32,
    loc_ripple_freq: i32,
    loc_ripple_speed: i32,
    loc_time: i32,
    loc_refraction: i32,
    loc_depth_color: i32,
    loc_depth_fade: i32,
    loc_depth_px: i32,
    loc_depth_steps: i32,
    loc_wall_px: i32,
    loc_wall_color: i32,
    loc_shallow_color: i32,
    loc_shallow_px: i32,

    loc_crest_threshold: i32,
    loc_trough_threshold: i32,
    loc_foam_threshold: i32,
    loc_crest_color: i32,
    loc_trough_color: i32,
    loc_foam_color: i32,
    loc_row_drift: i32,
    loc_patch_scale: i32,
    loc_patch_threshold: i32,
    loc_patch_ripple: i32,
    loc_patch_morph: i32,
    loc_patch_color: i32,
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
            loc_texel: location(shader, "texel"),
            loc_uv_min_y: location(shader, "uvMinY"),
            loc_uv_max_y: location(shader, "uvMaxY"),
            loc_grid_top_y: location(shader, "gridTopY"),
            loc_debug_view: location(shader, "debugView"),

            loc_underwater: location(shader, "underwater"),
            loc_framebuffer_size: location(shader, "framebufferSize"),
            loc_block_top_y: location(shader, "blockTopY"),
            loc_block_height: location(shader, "blockHeight"),
            loc_ripple_amp: location(shader, "rippleAmp"),
            loc_ripple_freq: location(shader, "rippleFreq"),
            loc_ripple_speed: location(shader, "rippleSpeed"),
            loc_time: location(shader, "time"),
            loc_refraction: location(shader, "refraction"),
            loc_depth_color: location(shader, "depthColor"),
            loc_depth_fade: location(shader, "depthFade"),
            loc_depth_px: location(shader, "depthPx"),
            loc_depth_steps: location(shader, "depthSteps"),
            loc_wall_px: location(shader, "wallPx"),
            loc_wall_color: location(shader, "wallColor"),
            loc_shallow_color: location(shader, "shallowColor"),
            loc_shallow_px: location(shader, "shallowPx"),

            loc_crest_threshold: location(shader, "crestThreshold"),
            loc_trough_threshold: location(shader, "troughThreshold"),
            loc_foam_threshold: location(shader, "foamThreshold"),
            loc_crest_color: location(shader, "crestColor"),
            loc_trough_color: location(shader, "troughColor"),
            loc_foam_color: location(shader, "foamColor"),
            loc_row_drift: location(shader, "rowDrift"),
            loc_patch_scale: location(shader, "patchScale"),
            loc_patch_threshold: location(shader, "patchThreshold"),
            loc_patch_ripple: location(shader, "patchRipple"),
            loc_patch_morph: location(shader, "patchMorph"),
            loc_patch_color: location(shader, "patchColor"),
        }
    }

    // Draws grid rows src_y .. src_y + src_h (pixels) of the water's height texture over the block, full width.
    // grid_top_y is the world y of the grid's first row.
    fn draw_block(&self, water: &Water, src_y: f32, src_h: f32, block: WaterBlock, grid_top_y: f32, pass: WaterPass, time: f32) {
        let cfg = water_config();
        let reflection = crate::reflection::reflection_config();
        let texture = water.texture;
        let tex_h = texture.height as f32;
        // Neighbour samples clamp to the block, so its edges (banks) have no slope.
        let uv_min_y = (src_y + 0.5) / tex_h;
        let uv_max_y = (src_y + src_h - 0.5) / tex_h;

        unsafe {
            raylib_sys::BeginShaderMode(self.shader);
            // After BeginShaderMode: raylib forgets bound samplers whenever it flushes a batch.
            raylib_sys::SetShaderValueTexture(self.shader, self.loc_underwater, water.underwater.texture);
        }

        set_int(self.shader, self.loc_mode, if pass == WaterPass::Underwater { 0 } else { 1 });
        set_vec2(self.shader, self.loc_texel, 1.0 / texture.width as f32, 1.0 / tex_h);
        set_float(self.shader, self.loc_uv_min_y, uv_min_y);
        set_float(self.shader, self.loc_uv_max_y, uv_max_y);
        set_float(self.shader, self.loc_grid_top_y, grid_top_y);
        set_int(self.shader, self.loc_debug_view, if cfg.debug_view { 1 } else { 0 });

        set_vec2(self.shader, self.loc_framebuffer_size, water.underwater.texture.width as f32, water.underwater.texture.height as f32);
        set_float(self.shader, self.loc_block_top_y, block.top);
        set_float(self.shader, self.loc_block_height, block.height);
        set_float(self.shader, self.loc_ripple_amp, reflection.mirror_ripple_px);
        set_float(self.shader, self.loc_ripple_freq, reflection.mirror_ripple_freq);
        set_float(self.shader, self.loc_ripple_speed, reflection.mirror_ripple_speed);
        set_float(self.shader, self.loc_time, time);
        set_float(self.shader, self.loc_refraction, cfg.underwater_refraction);
        set_color(self.shader, self.loc_depth_color, *cfg.depth_color);
        set_float(self.shader, self.loc_depth_fade, cfg.depth_fade.clamp(0.0, 1.0));
        set_float(self.shader, self.loc_depth_px, cfg.depth_px.max(1.0));
        set_int(self.shader, self.loc_depth_steps, cfg.depth_steps.max(0));
        set_float(self.shader, self.loc_wall_px, water.wall_px());
        set_color(self.shader, self.loc_wall_color, *cfg.bank_wall_color);
        set_color(self.shader, self.loc_shallow_color, crate::sprites::with_opacity(*cfg.shallow_color, cfg.shallow_opacity));
        set_float(self.shader, self.loc_shallow_px, cfg.shallow_px.max(0.0));

        set_float(self.shader, self.loc_crest_threshold, cfg.crest_threshold);
        set_float(self.shader, self.loc_trough_threshold, cfg.trough_threshold);
        set_float(self.shader, self.loc_foam_threshold, cfg.foam_threshold);
        set_color(self.shader, self.loc_crest_color, crate::sprites::with_opacity(*cfg.crest_color, cfg.crest_opacity));
        set_color(self.shader, self.loc_trough_color, crate::sprites::with_opacity(*cfg.trough_color, cfg.trough_opacity));
        set_color(self.shader, self.loc_foam_color, crate::sprites::with_opacity(*cfg.foam_color, cfg.foam_opacity));
        unsafe {
            let mut row_drift = [0.0f32; GRID_ROWS as usize];
            for (i, drift) in water.row_drift.iter().enumerate() {
                row_drift[i] = drift.unwrap_or(0.0);
            }
            raylib_sys::SetShaderValueV(self.shader, self.loc_row_drift, row_drift.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_FLOAT as i32, GRID_ROWS);
        }
        set_float(self.shader, self.loc_patch_scale, cfg.patch_scale);
        set_float(self.shader, self.loc_patch_threshold, cfg.patch_threshold);
        set_float(self.shader, self.loc_patch_ripple, cfg.patch_ripple);
        set_float(self.shader, self.loc_patch_morph, cfg.patch_morph);
        set_color(self.shader, self.loc_patch_color, crate::sprites::with_opacity(*cfg.patch_color, cfg.patch_opacity));

        unsafe {
            raylib_sys::DrawTexturePro(
                texture,
                raylib_sys::Rectangle { x: 0.0, y: src_y, width: GRID_W as f32, height: src_h },
                raylib_sys::Rectangle { x: 0.0, y: block.top, width: GRID_W as f32, height: src_h },
                raylib_sys::Vector2 { x: 0.0, y: 0.0 },
                0.0,
                raylib_sys::Color { r: 255, g: 255, b: 255, a: 255 });
            raylib_sys::EndShaderMode();
        }
    }
}

// A log's row, (x in tiles, row, dx).
fn log_row(log: &(f32, i32, f32)) -> i32 {
    log.1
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
