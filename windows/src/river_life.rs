// Life in the river (water.rs): weeds on the riverbed, fish shadows gliding under the surface, water striders
// skating on it, and leaves drifting downstream. Each river row gets its weeds, fish and striders when it first
// comes onto the grid (seeded from the map seed, round and row, so a row always has the same ones); leaves drift
// in from the upstream edge. Fish and striders scatter from players' splashes; striders and rising fish make
// small ripples. Weeds are rope stalks (grass.rs) leaning with the current, pushed by the water's slope and
// splashes.
//
// Visual only: stepped in Client::tick after the water, drawn without changing anything. Weeds and fish draw into
// the underwater layer (draw_under), striders and leaves on the surface under the logs (draw_on_surface).

use std::mem::MaybeUninit;

use crossy_multi_core::{map::{Map, RowType}, math::V2};
use fields_iter::FieldsInspect;
use froggy_rand::{FroggyGenArgs, FroggyRand};

use crate::{config_types::ConfigColor, grass::GrassStalk, rope::RopeWorld, water::{Water, GRID_ROWS}};

#[derive(Debug, Default, FieldsInspect)]
pub struct RiverLifeConfig {
    pub enabled: bool,

    // Fish: up to fish_max_per_row per river row, each there with fish_chance. Wander at fish_speed (pixels per
    // tick), turning by up to fish_turn radians a tick; dart away at fish_flee_speed from splashes within
    // fish_flee_radius, slowing by fish_flee_decay a tick. Now and then rise to the surface (a small ripple).
    pub fish_max_per_row: i32,
    pub fish_chance: f32,
    pub fish_speed: f32,
    pub fish_turn: f32,
    pub fish_flee_radius: f32,
    pub fish_flee_speed: f32,
    pub fish_flee_decay: f32,
    pub fish_rise_chance: f32,
    pub fish_rise_impulse: f32,
    pub fish_color: ConfigColor,
    pub fish_opacity: f32,

    // Water striders: up to strider_max_per_row per river row, each there with strider_chance. Still, then a skate
    // (with strider_skate_chance a tick) at strider_skate_speed, slowing by strider_friction a tick, leaving a ripple.
    // Skate away from splashes within strider_flee_radius.
    pub strider_max_per_row: i32,
    pub strider_chance: f32,
    pub strider_skate_chance: f32,
    pub strider_skate_speed: f32,
    pub strider_friction: f32,
    pub strider_skate_impulse: f32,
    pub strider_flee_radius: f32,
    pub strider_color: ConfigColor,
    pub strider_opacity: f32,

    // Leaves: the chance per river row per tick of one drifting in from upstream, at leaf_drift times the row's
    // current (its logs' speed).
    pub leaf_chance: f32,
    pub leaf_drift: f32,
    pub leaf_color_0: ConfigColor,
    pub leaf_color_1: ConfigColor,

    // Weeds on the riverbed: long ribbons (rope stalks, grass.rs) in the underwater layer, lying along the current
    // and waving. Up to weed_tufts_per_row clumps per river row, each there with weed_chance, of weed_stalks ribbons
    // spread weed_spread pixels; rooted weed_root_px (from, to) below the row's top, and at least weed_min_depth_px
    // below the river's top so they keep clear of the reflection band.
    // Each is weed_length pixels long, skewed towards the short end by weed_length_skew (1 as the range gives, 3
    // mostly short with a few long), in ropes of about weed_segment_len.
    pub weed_tufts_per_row: i32,
    pub weed_chance: f32,
    pub weed_stalks: FroggyGenArgs,
    pub weed_spread: f32,
    pub weed_length: FroggyGenArgs,
    pub weed_length_skew: f32,
    pub weed_segment_len: f32,
    pub weed_root_px: FroggyGenArgs,
    pub weed_min_depth_px: f32,
    // Rest direction: weed_lie pixels downstream for each pixel up the screen (0 standing, 3 nearly lying along the
    // current; still water picks a way per row), turned by up to weed_angle_jitter radians per ribbon. Held there by
    // a push of weed_stand along it, weed_stand_falloff times less each node along. Velocity kept per tick.
    pub weed_lie: f32,
    pub weed_angle_jitter: f32,
    pub weed_stand: f32,
    pub weed_stand_falloff: f32,
    pub weed_drag: f32,
    // Moved by the water: pixels a tick per unit of its slope, downhill; a wave travelling root to tip, a sideways
    // push of weed_wave_amp pixels a tick, every weed_wave_period ticks, weed_wave_length pixels from crest to
    // crest along the ribbon; and a shove from splashes within weed_splash_radius.
    pub weed_water_push: f32,
    pub weed_wave_amp: f32,
    pub weed_wave_period: f32,
    pub weed_wave_length: f32,
    pub weed_splash_push: f32,
    pub weed_splash_radius: f32,
    pub weed_color: ConfigColor,
    pub weed_tip_color: ConfigColor,
    // Blended over the riverbed at this opacity (overlapping stalks build up).
    pub weed_opacity: f32,
}

pub static mut g_river_life_config: MaybeUninit<RiverLifeConfig> = MaybeUninit::uninit();

pub fn river_life_config() -> &'static RiverLifeConfig {
    unsafe { g_river_life_config.assume_init_ref() }
}

// Which part of the river something lives in: under the surface (fish) or on it (striders, leaves).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layer {
    Under,
    Surface,
}

// A sample of args moved towards its min by skew: where it falls in (min, max) is raised to the power skew, so
// above 1 most land near min with a tail up to max.
pub fn skewed(value: f32, args: FroggyGenArgs, skew: f32) -> f32 {
    let span = args.max - args.min;
    if span <= 0.0 {
        return args.min;
    }
    let t = ((value - args.min) / span).clamp(0.0, 1.0);
    args.min + t.powf(skew.max(0.01)) * span
}

fn in_layer(water: &Water, layer: Layer, x: f32, y: f32) -> bool {
    match layer {
        Layer::Under => water.is_under_px(x, y),
        Layer::Surface => water.is_surface_px(x, y),
    }
}

struct Fish {
    pos: V2,
    heading: f32,
    // Extra speed from fleeing a splash, decaying.
    flee: V2,
    // 0 small, 1 big.
    size: u8,
}

struct Strider {
    pos: V2,
    vel: V2,
}

struct Leaf {
    pos: V2,
    row: i32,
    // Which of the two leaf colours, and the tick it was spawned (for its tumble).
    color: u8,
    born: i32,
}

// A river row's weeds, with their own rope world so the row's weeds go when it leaves the grid.
struct WeedRow {
    row: i32,
    rope_world: RopeWorld,
    stalks: Vec<GrassStalk>,
}

pub struct RiverLife {
    round_id: u8,
    // World rows whose fish and striders have been spawned.
    populated: Vec<i32>,
    fish: Vec<Fish>,
    striders: Vec<Strider>,
    leaves: Vec<Leaf>,
    weeds: Vec<WeedRow>,
    t: i32,
}

impl RiverLife {
    pub fn new() -> Self {
        Self {
            round_id: u8::MAX,
            populated: Vec::new(),
            fish: Vec::new(),
            striders: Vec::new(),
            leaves: Vec::new(),
            weeds: Vec::new(),
            t: 0,
        }
    }

    // Once per tick, after the water.
    pub fn tick(&mut self, water: &mut Water, map: &Map) {
        let cfg = river_life_config();
        self.t += 1;

        if water.round_id() != self.round_id {
            self.round_id = water.round_id();
            self.populated.clear();
            self.fish.clear();
            self.striders.clear();
            self.leaves.clear();
            self.weeds.clear();
        }

        if !cfg.enabled || !crate::water::water_config().enabled {
            self.fish.clear();
            self.striders.clear();
            self.leaves.clear();
            self.weeds.clear();
            self.populated.clear();
            return;
        }

        self.populate(water, map);
        self.tick_fish(water);
        self.tick_striders(water);
        self.tick_leaves(water);
        self.tick_weeds(water);
    }

    // Spawns fish and striders in river rows new to the grid; forgets rows that have left it.
    fn populate(&mut self, water: &Water, map: &Map) {
        let cfg = river_life_config();
        let mut still_here = Vec::with_capacity(self.populated.len());
        for &row in self.populated.iter() {
            if water.is_water_row(row) {
                still_here.push(row);
            }
        }
        self.populated = still_here;

        let mut weeds_still_here = Vec::with_capacity(self.weeds.len());
        for weed_row in self.weeds.drain(..) {
            if water.is_water_row(weed_row.row) {
                weeds_still_here.push(weed_row);
            }
        }
        self.weeds = weeds_still_here;

        for r in 0..GRID_ROWS {
            let row = water.top_row() + r;
            if !water.is_water_row(row) || self.populated.contains(&row) {
                continue;
            }
            self.populated.push(row);

            let rand = FroggyRand::from_hash((map.get_seed(), self.round_id, row));
            for i in 0..cfg.fish_max_per_row.max(0) {
                let rand = rand.subrand(("fish", i));
                if rand.gen_unit("there") >= cfg.fish_chance {
                    continue;
                }
                let pos = V2::new(4.0 + rand.gen_unit("x") * 152.0, (row * 8) as f32 + 2.0 + rand.gen_unit("y") * 4.0);
                if !water.is_under_px(pos.x, pos.y) {
                    continue;
                }
                self.fish.push(Fish {
                    pos,
                    heading: if rand.gen_unit("dir") < 0.5 { 0.0 } else { std::f32::consts::PI },
                    flee: V2::default(),
                    size: if rand.gen_unit("size") < 0.3 { 1 } else { 0 },
                });
            }
            for i in 0..cfg.strider_max_per_row.max(0) {
                let rand = rand.subrand(("strider", i));
                if rand.gen_unit("there") >= cfg.strider_chance {
                    continue;
                }
                let pos = V2::new(4.0 + rand.gen_unit("x") * 152.0, (row * 8) as f32 + 1.0 + rand.gen_unit("y") * 6.0);
                if !water.is_surface_px(pos.x, pos.y) {
                    continue;
                }
                self.striders.push(Strider {
                    pos,
                    vel: V2::default(),
                });
            }

            self.weeds.push(Self::spawn_weeds(water, map, self.round_id, row, rand.subrand("weeds")));
        }
    }

    fn spawn_weeds(water: &Water, map: &Map, round_id: u8, row: i32, rand: FroggyRand) -> WeedRow {
        let cfg = river_life_config();
        let mut weed_row = WeedRow {
            row,
            rope_world: RopeWorld::default(),
            stalks: Vec::new(),
        };

        // Downstream: the way the row's logs go (from the map, as the measured current is zero on a round's first
        // tick). The lobby river is still; pick a way per row.
        let downstream = match map.get_row(round_id, row).row_type {
            RowType::River(descr) => if descr.inverted { -1.0 } else { 1.0 },
            _ => if rand.gen_unit("still_way") < 0.5 { -1.0 } else { 1.0 },
        };
        let lie = V2::new(downstream * cfg.weed_lie, -1.0).norm();

        // The river's top (world pixels), for keeping roots below the reflection band.
        let mut top_row = row;
        while crate::reflection::is_water(&map.get_row(round_id, top_row - 1).row_type) {
            top_row -= 1;
        }
        let river_top = (top_row * 8) as f32;

        for i in 0..cfg.weed_tufts_per_row.max(0) {
            let rand = rand.subrand(i);
            if rand.gen_unit("there") >= cfg.weed_chance {
                continue;
            }
            let center_x = 4.0 + rand.gen_unit("x") * 152.0;
            let stalks = rand.gen_args("stalks", cfg.weed_stalks).round().max(1.0) as i32;
            for s in 0..stalks {
                let rand = rand.subrand(("stalk", s));
                let root = V2::new(
                    (center_x + (rand.gen_unit("dx") * 2.0 - 1.0) * cfg.weed_spread).floor() + 0.5,
                    (row * 8) as f32 + rand.gen_args("y", cfg.weed_root_px).floor() + 0.5);
                if !water.is_under_px(root.x, root.y) || root.y - river_top < cfg.weed_min_depth_px {
                    continue;
                }
                let length = skewed(rand.gen_args("length", cfg.weed_length), cfg.weed_length, cfg.weed_length_skew).max(0.5);
                let segments = (length / cfg.weed_segment_len.max(0.5)).round().max(1.0);
                let segment_len = length / segments;
                let segments = segments as usize;
                let turn = (rand.gen_unit("turn") * 2.0 - 1.0) * cfg.weed_angle_jitter;
                let (sin, cos) = turn.sin_cos();
                let dir = V2::new(lie.x * cos - lie.y * sin, lie.x * sin + lie.y * cos);
                weed_row.stalks.push(GrassStalk::create(&mut weed_row.rope_world, root, dir, segments, segment_len));
            }
        }
        weed_row
    }

    fn tick_weeds(&mut self, water: &Water) {
        let cfg = river_life_config();
        let splashes = water.splashes();
        let wave_phase = if cfg.weed_wave_period > 0.0 {
            self.t as f32 / cfg.weed_wave_period * std::f32::consts::TAU
        }
        else {
            0.0
        };
        let wave_k = if cfg.weed_wave_length > 0.0 { std::f32::consts::TAU / cfg.weed_wave_length } else { 0.0 };

        for weed_row in self.weeds.iter_mut() {
            let rope_world = &mut weed_row.rope_world;
            for stalk in weed_row.stalks.iter() {
                stalk.stand(rope_world, stalk.rest_dir, cfg.weed_stand, cfg.weed_stand_falloff);

                let root = stalk.root(rope_world);
                // Sideways to the ribbon. Neighbouring ribbons wave out of step.
                let across = V2::new(-stalk.rest_dir.y, stalk.rest_dir.x);
                let offset = root.x * 0.7 + root.y * 1.3;
                let n = stalk.child_ids.len() as f32;
                let mut along = 0.0;
                let mut prev = root;
                for (i, &id) in stalk.child_ids.iter().enumerate() {
                    let node = &mut rope_world.nodes[id];
                    along += node.pos.dist(prev);
                    prev = node.pos;
                    // Further along the ribbon is in more of the flow.
                    let reach = (i + 1) as f32 / n;
                    let slope = water.slope_at(node.pos.x, node.pos.y);
                    node.pos += slope * (-cfg.weed_water_push * reach);
                    let wave = (wave_phase - along * wave_k + offset).sin() * cfg.weed_wave_amp;
                    node.pos += across * (wave * reach);

                    for splash in splashes.iter() {
                        let away = node.pos - *splash;
                        let d = away.mag();
                        if d < cfg.weed_splash_radius && d > 0.01 {
                            node.pos += away.norm() * (cfg.weed_splash_push * (1.0 - d / cfg.weed_splash_radius));
                        }
                    }

                    node.damp(cfg.weed_drag.clamp(0.0, 1.0));
                }
            }
            rope_world.tick(1.0);
        }
    }

    // Moves p by step, unless that leaves the water: then the move is cancelled and the return says which axes
    // bounced (x, y).
    fn move_in_water(water: &Water, layer: Layer, pos: &mut V2, step: V2) -> (bool, bool) {
        let target = *pos + step;
        if in_layer(water, layer, target.x, target.y) {
            *pos = target;
            return (false, false);
        }
        let x_ok = in_layer(water, layer, target.x, pos.y);
        let y_ok = in_layer(water, layer, pos.x, target.y);
        if x_ok {
            pos.x = target.x;
        }
        if y_ok {
            pos.y = target.y;
        }
        (!x_ok, !y_ok)
    }

    fn tick_fish(&mut self, water: &mut Water) {
        let cfg = river_life_config();
        let splashes: Vec<V2> = water.splashes().to_vec();
        let mut kept = Vec::with_capacity(self.fish.len());
        for (i, mut fish) in self.fish.drain(..).enumerate() {
            if !water.is_water_px(fish.pos.x, fish.pos.y) {
                // Its row scrolled off.
                continue;
            }
            let rand = FroggyRand::from_hash((self.t, i, (fish.pos.x * 4.0) as i32));

            for splash in splashes.iter() {
                let away = fish.pos - *splash;
                let d = away.mag();
                if d < cfg.fish_flee_radius && d > 0.01 {
                    fish.flee = away.norm() * cfg.fish_flee_speed;
                    fish.heading = away.y.atan2(away.x);
                }
            }

            fish.heading += (rand.gen_unit("turn") * 2.0 - 1.0) * cfg.fish_turn;
            // Mostly swim along the river.
            let along = if fish.heading.cos() >= 0.0 { 0.0 } else { std::f32::consts::PI };
            fish.heading += (along - fish.heading) * 0.02;

            let step = V2::norm_from_angle(fish.heading) * cfg.fish_speed + fish.flee;
            fish.flee = fish.flee * cfg.fish_flee_decay.clamp(0.0, 1.0);
            let (bounce_x, bounce_y) = Self::move_in_water(water, Layer::Under, &mut fish.pos, step);
            if bounce_x {
                fish.heading = std::f32::consts::PI - fish.heading;
                fish.flee.x = -fish.flee.x;
            }
            if bounce_y {
                fish.heading = -fish.heading;
                fish.flee.y = -fish.flee.y;
            }

            if rand.gen_unit("rise") < cfg.fish_rise_chance {
                water.impulse(fish.pos, cfg.fish_rise_impulse, 1.5);
            }
            kept.push(fish);
        }
        self.fish = kept;
    }

    fn tick_striders(&mut self, water: &mut Water) {
        let cfg = river_life_config();
        let splashes: Vec<V2> = water.splashes().to_vec();
        let mut kept = Vec::with_capacity(self.striders.len());
        for (i, mut strider) in self.striders.drain(..).enumerate() {
            if !water.is_water_px(strider.pos.x, strider.pos.y) {
                continue;
            }
            let rand = FroggyRand::from_hash((self.t, i, (strider.pos.y * 4.0) as i32, 7));

            let mut skate = None;
            for splash in splashes.iter() {
                let away = strider.pos - *splash;
                let d = away.mag();
                if d < cfg.strider_flee_radius && d > 0.01 {
                    skate = Some(away.norm());
                }
            }
            if skate.is_none() && strider.vel.mag2() < 0.01 && rand.gen_unit("skate") < cfg.strider_skate_chance {
                let angle = rand.gen_unit("angle") * std::f32::consts::TAU;
                skate = Some(V2::norm_from_angle(angle));
            }
            if let Some(dir) = skate {
                strider.vel = dir * cfg.strider_skate_speed;
                water.impulse(strider.pos, cfg.strider_skate_impulse, 1.5);
            }

            let (bounce_x, bounce_y) = Self::move_in_water(water, Layer::Surface, &mut strider.pos, strider.vel);
            if bounce_x {
                strider.vel.x = -strider.vel.x;
            }
            if bounce_y {
                strider.vel.y = -strider.vel.y;
            }
            strider.vel = strider.vel * cfg.strider_friction.clamp(0.0, 1.0);
            kept.push(strider);
        }
        self.striders = kept;
    }

    fn tick_leaves(&mut self, water: &Water) {
        let cfg = river_life_config();

        for r in 0..GRID_ROWS {
            let row = water.top_row() + r;
            if !water.is_water_row(row) {
                continue;
            }
            let flow = water.row_flow(row) * cfg.leaf_drift;
            if flow == 0.0 {
                continue;
            }
            let rand = FroggyRand::from_hash((self.t, row, 11));
            if rand.gen_unit("leaf") < cfg.leaf_chance {
                let x = if flow > 0.0 { -2.0 } else { 161.0 };
                let y = (row * 8) as f32 + 1.0 + rand.gen_unit("y") * 5.0;
                // Leaves come in from off screen; the row's surface, below any bank face, is what matters.
                if water.is_surface_px(80.0, y) {
                    self.leaves.push(Leaf {
                        pos: V2::new(x, y),
                        row,
                        color: if rand.gen_unit("color") < 0.5 { 0 } else { 1 },
                        born: self.t,
                    });
                }
            }
        }

        let mut kept = Vec::with_capacity(self.leaves.len());
        for mut leaf in self.leaves.drain(..) {
            if !water.is_water_row(leaf.row) {
                continue;
            }
            leaf.pos.x += water.row_flow(leaf.row) * cfg.leaf_drift;
            if leaf.pos.x < -4.0 || leaf.pos.x > 164.0 {
                continue;
            }
            kept.push(leaf);
        }
        self.leaves = kept;
    }

    // Weeds then fish shadows, into the underwater layer (Client::draw_underwater_prepass). Inside its BeginMode2D.
    pub fn draw_under(&self) {
        let cfg = river_life_config();
        if !cfg.enabled {
            return;
        }
        let weed_base = crate::sprites::with_opacity(*cfg.weed_color, cfg.weed_opacity);
        let weed_tip = crate::sprites::with_opacity(*cfg.weed_tip_color, cfg.weed_opacity);
        for weed_row in self.weeds.iter() {
            for stalk in weed_row.stalks.iter() {
                stalk.draw(&weed_row.rope_world, weed_base, weed_tip);
            }
        }

        let col = crate::sprites::with_opacity(*cfg.fish_color, cfg.fish_opacity);
        for fish in self.fish.iter() {
            let x = fish.pos.x.floor() as i32;
            let y = fish.pos.y.floor() as i32;
            // Facing right: the body ahead of pos, the tail behind; mirrored facing left.
            let facing = if fish.heading.cos() >= 0.0 { 1 } else { -1 };
            let len = if fish.size == 1 { 4 } else { 3 };
            unsafe {
                for i in 0..len {
                    let bx = x + i * facing;
                    raylib_sys::DrawPixel(bx, y, col);
                    if fish.size == 1 || (i > 0 && i < len - 1) {
                        raylib_sys::DrawPixel(bx, y + 1, col);
                    }
                }
                raylib_sys::DrawPixel(x - facing, y, col);
            }
        }
    }

    // Striders and leaves, after the water's surface and before the logs.
    pub fn draw_on_surface(&self) {
        let cfg = river_life_config();
        if !cfg.enabled {
            return;
        }
        let body = crate::sprites::with_opacity(*cfg.strider_color, cfg.strider_opacity);
        let legs = crate::sprites::with_opacity(*cfg.strider_color, cfg.strider_opacity * 0.5);
        for strider in self.striders.iter() {
            let x = strider.pos.x.floor() as i32;
            let y = strider.pos.y.floor() as i32;
            unsafe {
                raylib_sys::DrawPixel(x, y, body);
                raylib_sys::DrawPixel(x - 1, y - 1, legs);
                raylib_sys::DrawPixel(x + 1, y - 1, legs);
                raylib_sys::DrawPixel(x - 1, y + 1, legs);
                raylib_sys::DrawPixel(x + 1, y + 1, legs);
            }
        }

        for leaf in self.leaves.iter() {
            let col = if leaf.color == 0 { *cfg.leaf_color_0 } else { *cfg.leaf_color_1 };
            let x = leaf.pos.x.floor() as i32;
            let y = leaf.pos.y.floor() as i32;
            // Tumbles between lying flat and on the diagonal.
            let diagonal = ((self.t - leaf.born) / 40) % 2 == 1;
            unsafe {
                raylib_sys::DrawPixel(x, y, col);
                if diagonal {
                    raylib_sys::DrawPixel(x + 1, y + 1, col);
                }
                else {
                    raylib_sys::DrawPixel(x + 1, y, col);
                }
            }
        }
    }
}
