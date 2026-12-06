// Life in the river (water.rs): fish shadows gliding under the surface, water striders skating on it, and leaves
// drifting downstream. Each river row gets its fish and striders when it first comes onto the grid (seeded from
// the map seed, round and row, so a row always has the same ones); leaves drift in from the upstream edge. Fish
// and striders scatter from players' splashes; striders and rising fish make small ripples.
//
// Visual only: stepped in Client::tick after the water, drawn without changing anything. Fish draw under the
// reflection band (draw_under), striders and leaves on the surface under the logs (draw_on_surface).

use std::mem::MaybeUninit;

use crossy_multi_core::math::V2;
use fields_iter::FieldsInspect;
use froggy_rand::FroggyRand;

use crate::{config_types::ConfigColor, water::{Water, GRID_ROWS}};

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

pub struct RiverLife {
    round_id: u8,
    // World rows whose fish and striders have been spawned.
    populated: Vec<i32>,
    fish: Vec<Fish>,
    striders: Vec<Strider>,
    leaves: Vec<Leaf>,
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
            t: 0,
        }
    }

    // Once per tick, after the water.
    pub fn tick(&mut self, water: &mut Water, map_seed: u32) {
        let cfg = river_life_config();
        self.t += 1;

        if water.round_id() != self.round_id {
            self.round_id = water.round_id();
            self.populated.clear();
            self.fish.clear();
            self.striders.clear();
            self.leaves.clear();
        }

        if !cfg.enabled || !crate::water::water_config().enabled {
            self.fish.clear();
            self.striders.clear();
            self.leaves.clear();
            self.populated.clear();
            return;
        }

        self.populate(water, map_seed);
        self.tick_fish(water);
        self.tick_striders(water);
        self.tick_leaves(water);
    }

    // Spawns fish and striders in river rows new to the grid; forgets rows that have left it.
    fn populate(&mut self, water: &Water, map_seed: u32) {
        let cfg = river_life_config();
        let mut still_here = Vec::with_capacity(self.populated.len());
        for &row in self.populated.iter() {
            if water.is_water_row(row) {
                still_here.push(row);
            }
        }
        self.populated = still_here;

        for r in 0..GRID_ROWS {
            let row = water.top_row() + r;
            if !water.is_water_row(row) || self.populated.contains(&row) {
                continue;
            }
            self.populated.push(row);

            let rand = FroggyRand::from_hash((map_seed, self.round_id, row));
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

    // Fish shadows, after the riverbed and before the reflection band. Inside the main pass's BeginMode2D.
    pub fn draw_under(&self) {
        let cfg = river_life_config();
        if !cfg.enabled {
            return;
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
