// Grass stalks, ported from Crunda's core/src/simulation/grass.rs: a chain of rope segments (rope.rs) from a fixed
// root, stood up each tick by a force along a rest direction that weakens up the stalk, so the tip is the
// floppiest. Crunda stands its stalks along the planet's normal; Road Toads is top-down, so the caller gives the
// direction (up the screen for something standing, leaning with a current for weeds).
//
// Used for the weeds on the riverbed (river_life.rs) and the grass patches on path rows (GrassField, below).
// Whatever moves the stalks (the water, players, cars, the breeze) nudges their nodes before RopeWorld::tick.

use std::mem::MaybeUninit;

use crossy_multi_core::{map::{Map, RowType}, math::V2};
use fields_iter::FieldsInspect;
use froggy_rand::{FroggyGenArgs, FroggyRand};

use crate::{config_types::ConfigColor, entities::Car, player_local::PlayerLocal, rope::{NodeType, RopeWorld}};

// Grass patches on path rows: clumps of stalks that wave in a rolling breeze, part round players, flatten where they
// land and get swept by passing cars.
#[derive(Debug, Default, FieldsInspect)]
pub struct GrassConfig {
    pub enabled: bool,

    // Up to patches_per_row patches on each path row, each there with patch_chance, patch_width pixels across. A
    // patch is bushes: fan_density per pixel of width, bunched towards the middle, rooted root_px below the row's
    // top. Each bush is fan_stalks stalks from one root, fanned evenly across fan_spread radians either side of
    // straight up (each turned by up to fan_jitter), the outer ones shorter by fan_taper (0 none, 1 nothing at the
    // edge).
    pub patches_per_row: i32,
    pub patch_chance: f32,
    // The same in the flies arena's room.
    pub arena_patch_chance: f32,
    pub patch_width: FroggyGenArgs,
    pub fan_density: f32,
    pub fan_stalks: FroggyGenArgs,
    pub fan_spread: f32,
    pub fan_jitter: f32,
    pub fan_taper: f32,
    pub root_px: FroggyGenArgs,
    // Stalks rooted this far below their row's top or more draw in front of players on the row (in depth order
    // with the entities); the rest draw on the ground behind them.
    pub front_root_px: f32,
    // Stalk length in pixels, skewed towards the short end by length_skew (as the weeds), and shorter towards a
    // patch's edges by edge_taper (0 none, 1 nothing at the edge). In ropes of about segment_len.
    pub length: FroggyGenArgs,
    pub length_skew: f32,
    pub edge_taper: f32,
    pub segment_len: f32,

    // Standing up: a push of stand along up the screen, stand_falloff times less each node up. Velocity kept per
    // tick.
    pub stand: f32,
    pub stand_falloff: f32,
    pub drag: f32,
    // The breeze: a sideways push of breeze_amp pixels a tick, in waves breeze_wavelength pixels apart rolling
    // across every breeze_period ticks.
    pub breeze_amp: f32,
    pub breeze_period: f32,
    pub breeze_wavelength: f32,
    // Players push stalks within player_radius of a point player_offset from their top left away, by player_push
    // at the point, and drag them along as they move, by player_sweep per pixel moved; landing shoves within
    // land_radius by land_push. A point above the player catches only the stalks' tips, for a gentler push.
    pub player_offset: V2,
    pub player_radius: f32,
    pub player_push: f32,
    pub player_sweep: f32,
    pub land_radius: f32,
    pub land_push: f32,
    // Cars sweep stalks within car_radius of them along with them, by car_push per pixel a tick they move.
    pub car_radius: f32,
    pub car_push: f32,

    // Each bush is colour a or (with color_b_chance) b, shading from its base to its tip colour, like the ground's
    // two checker colours.
    pub color_a: ConfigColor,
    pub tip_color_a: ConfigColor,
    pub color_b: ConfigColor,
    pub tip_color_b: ConfigColor,
    pub color_b_chance: f32,
}

pub static mut g_grass_config: MaybeUninit<GrassConfig> = MaybeUninit::uninit();

pub fn grass_config() -> &'static GrassConfig {
    unsafe { g_grass_config.assume_init_ref() }
}

pub struct GrassStalk {
    pub root_node: usize,
    // The free nodes, root to tip.
    pub child_ids: Vec<usize>,
    // The way it grew, for standing it back up that way.
    pub rest_dir: V2,
}

impl GrassStalk {
    // A straight stalk of segments ropes, each segment_len long, from root along dir (a unit vector).
    pub fn create(rope_world: &mut RopeWorld, root: V2, dir: V2, segments: usize, segment_len: f32) -> Self {
        let root_node = rope_world.add_node_p(root);
        rope_world.nodes[root_node].node_type = NodeType::Fixed;

        let mut child_ids = Vec::with_capacity(segments);
        let mut prev = root_node;
        let mut p = root;
        for _ in 0..segments {
            p += dir * segment_len;
            let node = rope_world.add_node_p(p);
            rope_world.add_rope(prev, node);
            prev = node;
            child_ids.push(node);
        }

        Self {
            root_node,
            child_ids,
            rest_dir: dir,
        }
    }

    pub fn root(&self, rope_world: &RopeWorld) -> V2 {
        rope_world.nodes[self.root_node].pos
    }

    // Crunda's up_force: pushes each node along dir, force at the first and falloff times less each node further
    // up. A push rather than a spring, so the stalk ends up straight along dir with its tip free to wave.
    pub fn stand(&self, rope_world: &mut RopeWorld, dir: V2, force: f32, falloff: f32) {
        let mut scale = force;
        for &id in self.child_ids.iter() {
            rope_world.nodes[id].pos += dir * scale;
            scale *= falloff;
        }
    }

    // The stalk as pixel lines, base_col at the root shading to tip_col at the tip.
    pub fn draw(&self, rope_world: &RopeWorld, base_col: raylib_sys::Color, tip_col: raylib_sys::Color) {
        let n = self.child_ids.len();
        let mut from = self.root(rope_world);
        for (i, &id) in self.child_ids.iter().enumerate() {
            let to = rope_world.nodes[id].pos;
            let t = if n > 1 { i as f32 / (n - 1) as f32 } else { 1.0 };
            let col = crate::lerp_color_rgba(base_col, tip_col, t);
            // Each segment after the first starts on the last one's end pixel; skip it so it isn't drawn twice.
            draw_pixel_line(from, to, col, i > 0);
            from = to;
        }
    }
}

// One pixel per step along the longer axis, so the line is unbroken and never doubles up.
fn draw_pixel_line(from: V2, to: V2, col: raylib_sys::Color, skip_first: bool) {
    let x0 = from.x.floor();
    let y0 = from.y.floor();
    let x1 = to.x.floor();
    let y1 = to.y.floor();
    let steps = (x1 - x0).abs().max((y1 - y0).abs()) as i32;
    let start = if skip_first { 1 } else { 0 };
    if steps == 0 {
        if !skip_first {
            unsafe { raylib_sys::DrawPixel(x0 as i32, y0 as i32, col) };
        }
        return;
    }
    for s in start..=steps {
        let t = s as f32 / steps as f32;
        let x = (x0 + (x1 - x0) * t).round() as i32;
        let y = (y0 + (y1 - y0) * t).round() as i32;
        unsafe { raylib_sys::DrawPixel(x, y, col) };
    }
}

// A path row's grass, with its own rope world so the row's grass goes when it leaves the screen.
struct GrassRow {
    row: i32,
    rope_world: RopeWorld,
    stalks: Vec<GrassStalk>,
    // Per stalk: whether it's colour b.
    color_b: Vec<bool>,
}

// A player as the grass saw them last tick, to tell when they land and how far they moved.
struct SeenPlayer {
    entity_id: i32,
    moving: bool,
    pos: V2,
}

pub struct GrassField {
    round_id: u8,
    rows: Vec<GrassRow>,
    seen_players: Vec<SeenPlayer>,
    // Last tick's car positions, in the map's order, to tell how far each moved.
    prev_cars: Vec<V2>,
    t: i32,
}

impl GrassField {
    pub fn new() -> Self {
        Self {
            round_id: u8::MAX,
            rows: Vec::new(),
            seen_players: Vec::new(),
            prev_cars: Vec::new(),
            t: 0,
        }
    }

    // For a new game (goto, restart).
    pub fn reset(&mut self) {
        self.round_id = u8::MAX;
        self.rows.clear();
        self.seen_players.clear();
        self.prev_cars.clear();
        self.t = 0;
    }

    // Once per tick after the players and cars. screen_y is the top row on screen.
    pub fn tick(&mut self, map: &Map, round_id: u8, screen_y: i32, players: &[PlayerLocal], cars: &[Car]) {
        let cfg = grass_config();
        self.t += 1;

        if round_id != self.round_id || !cfg.enabled {
            self.round_id = round_id;
            self.rows.clear();
            self.prev_cars.clear();
        }
        if !cfg.enabled {
            return;
        }

        self.populate(map, round_id, screen_y);

        // How far each car moved since last tick, matched by order; one that jumped (wrapped round, or the list
        // changed) counts as still.
        let mut car_moves = Vec::with_capacity(cars.len());
        for (i, car) in cars.iter().enumerate() {
            let mut dx = 0.0;
            if let Some(prev) = self.prev_cars.get(i) {
                if prev.y == car.pos.y && (car.pos.x - prev.x).abs() < 8.0 {
                    dx = car.pos.x - prev.x;
                }
            }
            car_moves.push(dx);
        }
        self.prev_cars.clear();
        for car in cars.iter() {
            self.prev_cars.push(car.pos);
        }

        // The feet of players on land with how far they moved this tick (pixels), and where they landed.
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
            // More than a hop in a tick is a teleport (a respawn, a new round), not a sweep.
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

        for grass_row in self.rows.iter_mut() {
            let rope_world = &mut grass_row.rope_world;
            let row_mid = (grass_row.row * 8) as f32 + 4.0;

            // Moving cars close enough to this row to sweep it: (index, how far they're from it across the row).
            let mut near_cars = Vec::new();
            if cfg.car_radius > 0.0 {
                for c in 0..cars.len() {
                    let across = (row_mid - cars[c].pos.y).abs() - 4.0;
                    if car_moves[c] != 0.0 && across < cfg.car_radius {
                        near_cars.push((c, across));
                    }
                }
            }

            for stalk in grass_row.stalks.iter() {
                stalk.stand(rope_world, stalk.rest_dir, cfg.stand, cfg.stand_falloff);

                let root = stalk.root(rope_world);
                let breeze = (breeze_phase - root.x * breeze_k).sin() * cfg.breeze_amp;
                let n = stalk.child_ids.len() as f32;
                for (i, &id) in stalk.child_ids.iter().enumerate() {
                    let node = &mut rope_world.nodes[id];
                    // Higher up the stalk bends more.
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

                    for &(c, across) in near_cars.iter() {
                        // Distance to the car's body, about 24 by 8 pixels round its position.
                        let along = (node.pos.x - cars[c].pos.x).abs() - 12.0;
                        let d = along.max(across).max(0.0);
                        if d < cfg.car_radius {
                            node.pos.x += car_moves[c] * cfg.car_push * (1.0 - d / cfg.car_radius) * reach;
                        }
                    }

                    node.damp(cfg.drag.clamp(0.0, 1.0));
                }
            }
            rope_world.tick(1.0);
        }
    }

    // Grows grass on path rows coming on screen; drops rows that have left it.
    fn populate(&mut self, map: &Map, round_id: u8, screen_y: i32) {
        let first = screen_y - 1;
        // Never ask the map for rows below the bottom of the level.
        let last = (screen_y + 21).min(19);

        let mut kept = Vec::with_capacity(self.rows.len());
        for grass_row in self.rows.drain(..) {
            if grass_row.row >= first && grass_row.row <= last {
                kept.push(grass_row);
            }
        }
        self.rows = kept;

        for row in first..=last {
            let mut have = false;
            for grass_row in self.rows.iter() {
                if grass_row.row == row {
                    have = true;
                }
            }
            if have {
                continue;
            }
            let rand = FroggyRand::from_hash((map.get_seed(), round_id, row, "grass"));
            match map.get_row(round_id, row).row_type {
                // Between the walls of trees.
                RowType::Path { wall_width } => {
                    let wall_width = wall_width as i32;
                    self.rows.push(grow_row(row, (wall_width + 1) * 8, (19 - wall_width) * 8, 0, grass_config().patch_chance, rand));
                }
                // The flies arena's room, not on its pillars.
                RowType::Arena { blocks } => {
                    let room = map.arena_layout();
                    let left = room.left * 8;
                    let right = (room.right + 1) * 8;
                    self.rows.push(grow_row(row, left, right, blocks, grass_config().arena_patch_chance, rand));
                }
                _ => {}
            }
        }
    }

    // The stalks behind players: on the ground, before the entities. Inside BeginMode2D.
    pub fn draw_back(&self) {
        let cfg = grass_config();
        if !cfg.enabled {
            return;
        }
        for grass_row in self.rows.iter() {
            for (i, stalk) in grass_row.stalks.iter().enumerate() {
                if !is_front(stalk, &grass_row.rope_world, grass_row.row) {
                    draw_stalk(grass_row, i);
                }
            }
        }
    }

    // Every stalk upside down about its root, for the reflection prepass. Inside its BeginMode2D.
    pub fn draw_reflected(&self) {
        if !grass_config().enabled {
            return;
        }
        for grass_row in self.rows.iter() {
            for (i, stalk) in grass_row.stalks.iter().enumerate() {
                crate::reflection::begin_mirror(stalk.root(&grass_row.rope_world).y + 0.5);
                draw_stalk(grass_row, i);
                crate::reflection::end_mirror();
            }
        }
    }

    // Each row's front stalks' depth (as entities' get_depth: world y, a player's is the top of their row), sorted,
    // with the row's index for draw_front. Client::draw_entities draws them in depth order with the entities, so
    // they're over players on their row and under those on the row below.
    pub fn front_depths(&self) -> Vec<(i32, usize)> {
        let cfg = grass_config();
        let mut depths = Vec::new();
        if !cfg.enabled {
            return depths;
        }
        for (i, grass_row) in self.rows.iter().enumerate() {
            depths.push((grass_row.row * 8 + cfg.front_root_px.floor() as i32, i));
        }
        depths.sort();
        depths
    }

    // One row's stalks in front of players (front_depths).
    pub fn draw_front(&self, index: usize) {
        let grass_row = &self.rows[index];
        for (i, stalk) in grass_row.stalks.iter().enumerate() {
            if is_front(stalk, &grass_row.rope_world, grass_row.row) {
                draw_stalk(grass_row, i);
            }
        }
    }
}

fn draw_stalk(grass_row: &GrassRow, i: usize) {
    let cfg = grass_config();
    let (base, tip) = if grass_row.color_b[i] { (*cfg.color_b, *cfg.tip_color_b) } else { (*cfg.color_a, *cfg.tip_color_a) };
    grass_row.stalks[i].draw(&grass_row.rope_world, base, tip);
}

// Whether a stalk is rooted far enough down its row (front_root_px or more) to draw in front of players on it.
fn is_front(stalk: &GrassStalk, rope_world: &RopeWorld, row: i32) -> bool {
    let offset = stalk.root(rope_world).y.floor() - (row * 8) as f32;
    offset >= grass_config().front_root_px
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

// A row's grass: patches of bushes (each there with patch_chance) rooted between min_x and max_x pixels, none on a tile
// with its bit set in blocks (bit x for column x).
fn grow_row(row: i32, min_x: i32, max_x: i32, blocks: u32, patch_chance: f32, rand: FroggyRand) -> GrassRow {
    let cfg = grass_config();
    let mut grass_row = GrassRow {
        row,
        rope_world: RopeWorld::default(),
        stalks: Vec::new(),
        color_b: Vec::new(),
    };

    let min_x = min_x as f32;
    let max_x = max_x as f32;
    if max_x <= min_x {
        return grass_row;
    }

    for p in 0..cfg.patches_per_row.max(0) {
        let rand = rand.subrand(p);
        if rand.gen_unit("there") >= patch_chance {
            continue;
        }
        let center = min_x + rand.gen_unit("x") * (max_x - min_x);
        let half = (rand.gen_args("width", cfg.patch_width) * 0.5).max(0.5);
        let bushes = (half * 2.0 * cfg.fan_density).round().max(1.0) as i32;
        for b in 0..bushes {
            let rand = rand.subrand(("bush", b));
            // Two samples, so bushes bunch towards the patch's middle.
            let x = rand.gen_froggy("x", center - half, center + half, 2).floor() + 0.5;
            if x < min_x || x >= max_x || blocks & (1 << (x as i32 / 8)) != 0 {
                continue;
            }
            let root = V2::new(x, (row * 8) as f32 + rand.gen_args("y", cfg.root_px).floor() + 0.5);
            let edge = ((x - center).abs() / half).min(1.0);
            let color_b = rand.gen_unit("color") < cfg.color_b_chance;

            let stalks = rand.gen_args("stalks", cfg.fan_stalks).round().max(1.0) as i32;
            for s in 0..stalks {
                let rand = rand.subrand(("stalk", s));
                // Evenly across the fan, -1 at the left edge to 1 at the right.
                let across = if stalks > 1 { s as f32 / (stalks - 1) as f32 * 2.0 - 1.0 } else { 0.0 };
                let angle = across * cfg.fan_spread + (rand.gen_unit("jitter") * 2.0 - 1.0) * cfg.fan_jitter;
                let dir = V2::new(angle.sin(), -angle.cos());

                let length = skewed(rand.gen_args("length", cfg.length), cfg.length, cfg.length_skew)
                    * (1.0 - cfg.edge_taper.clamp(0.0, 1.0) * edge)
                    * (1.0 - cfg.fan_taper.clamp(0.0, 1.0) * across.abs());
                if length < 1.0 {
                    continue;
                }
                let segments = (length / cfg.segment_len.max(0.5)).round().max(1.0);
                let segment_len = length / segments;
                grass_row.stalks.push(GrassStalk::create(&mut grass_row.rope_world, root, dir, segments as usize, segment_len));
                grass_row.color_b.push(color_b);
            }
        }
    }
    grass_row
}

// A sample of args moved towards its min by skew: where it falls in (min, max) is raised to the power skew, so
// above 1 most land near min with a tail up to max. For stalk lengths: mostly short with a few long.
pub fn skewed(value: f32, args: FroggyGenArgs, skew: f32) -> f32 {
    let span = args.max - args.min;
    if span <= 0.0 {
        return args.min;
    }
    let t = ((value - args.min) / span).clamp(0.0, 1.0);
    args.min + t.powf(skew.max(0.01)) * span
}
