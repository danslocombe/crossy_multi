// Gore: a death on the ground leaves a splat of blood. Droplets spray out (along the lane a car was driving, or all
// round), skid to a stop leaving smaller droplets behind them, wobble and settle, and merge where they touch: they're
// metaballs, as in Crunda's metaball.fs, but drawn as a field so separate splats merge too. Each droplet adds a soft
// round bump (1 - d^2/r^2)^2 into the field target (draw_field, a prepass); gore.fs then colours the field where it's
// over a threshold: a dark rim at the edge, the body, and a highlight on the edges of the thickest part facing the
// light. The field is the screen's size at the game's resolution, so the edges are hard pixel edges. Specks (single
// pixels and short dashes, thrown faster and wider) aren't in the field: they land around the splat and on it, in the
// body's colour or darker, so it isn't all smooth blobs.
//
// Splats follow the corpses: each corpse gets one (seeded from where it lies, so it's the same at any speed and on
// every peer), and when a corpse goes (a new round, or a rollback undoing the death) so does its splat. Stepped in
// Client::tick; drawn with the ground (Client::draw_ground), so the heat shimmer bends it and everything on the
// ground draws over it. Visual only. `set gore off`.

use std::mem::MaybeUninit;

use crossy_multi_core::{map::{Map, RowType}, math::V2};
use fields_iter::FieldsInspect;
use froggy_rand::{FroggyGenArgs, FroggyRand};

use crate::{c_str_leaky, config_types::ConfigColor, entities::{Corpse, EntityContainer}};

#[derive(Debug, Default, FieldsInspect)]
pub struct GoreConfig {
    pub enabled: bool,

    // Droplets pooled under the body, and sprayed out (all in pixels and ticks). A droplet's radius is its bump's: it
    // shows a little over half that, alone (see threshold).
    pub pool_count: i32,
    pub pool_offset: FroggyGenArgs,
    pub pool_radius: FroggyGenArgs,
    pub spray_count: FroggyGenArgs,
    pub spray_radius: FroggyGenArgs,
    pub spray_speed: FroggyGenArgs,
    // Radians either side of the car's direction (on a road); the rest go anywhere, at spray_anywhere_speed.
    pub spray_spread: f32,
    pub spray_anywhere_chance: f32,
    pub spray_anywhere_speed: FroggyGenArgs,
    // Speed kept per tick, on ice; under min_speed a droplet stops.
    pub friction: f32,
    pub ice_friction: f32,
    pub min_speed: f32,
    // A moving droplet leaves one trail_radius times its size every trail_every ticks.
    pub trail_every: i32,
    pub trail_radius: f32,
    // Droplets grow to full size over grow_ticks, and wobble by up to wobble of their size, dying away over
    // wobble_ticks.
    pub grow_ticks: f32,
    pub wobble: f32,
    pub wobble_rate: f32,
    pub wobble_ticks: f32,
    pub max_droplets: i32,

    // Specks: thrown like the spray, but further (their own friction) and wider, then drawn as a pixel, or a two
    // pixel dash along the way they went (dash_chance). Dark ones (dark_chance) in speck_dark_color.
    pub speck_count: FroggyGenArgs,
    pub speck_speed: FroggyGenArgs,
    pub speck_spread: f32,
    pub speck_anywhere_chance: f32,
    pub speck_friction: f32,
    pub speck_dash_chance: f32,
    pub speck_dark_chance: f32,
    pub speck_color: ConfigColor,
    pub speck_dark_color: ConfigColor,

    // The field (0 to 1): one droplet's bump peaks at peak. Blood where it's over threshold, the rim on its edge
    // pixels; the highlight where it's over highlight and the pixel highlight_offset away isn't.
    pub peak: f32,
    pub threshold: f32,
    // The threshold moves by up to edge_noise per world pixel (fixed noise), so edges are ragged.
    pub edge_noise: f32,
    pub highlight: f32,
    pub highlight_offset: V2,
    pub body_color: ConfigColor,
    pub rim_color: ConfigColor,
    pub highlight_color: ConfigColor,
}

pub static mut g_gore_config: MaybeUninit<GoreConfig> = MaybeUninit::uninit();

pub fn gore_config() -> &'static GoreConfig {
    unsafe { g_gore_config.assume_init_ref() }
}

const SCREEN: i32 = 160;
const KERNEL_SIZE: i32 = 32;

// The bottom of the level: rows from here down are never ground (and the map must not be asked for them).
const LEVEL_BOTTOM_ROW: i32 = 20;

struct Droplet {
    // The corpse it's from.
    corpse: i32,
    pos: V2,
    vel: V2,
    size: f32,
    // This tick's, from size, growing in and wobbling.
    radius: f32,
    age: i32,
    phase: f32,
    trail_t: i32,
}

struct Speck {
    corpse: i32,
    pos: V2,
    vel: V2,
    // The second pixel of a dash, from the first: back along the way it was thrown. None for a single pixel.
    dash: Option<(i32, i32)>,
    dark: bool,
}

pub struct Gore {
    droplets: Vec<Droplet>,
    specks: Vec<Speck>,
    // The corpses splattered so far.
    splats: Vec<i32>,
    field: raylib_sys::RenderTexture2D,
    kernel: raylib_sys::Texture2D,
    shader: GoreShader,
}

impl Gore {
    pub fn new() -> Self {
        Self {
            droplets: Vec::new(),
            specks: Vec::new(),
            splats: Vec::new(),
            field: unsafe { raylib_sys::LoadRenderTexture(SCREEN, SCREEN) },
            kernel: load_kernel(),
            shader: GoreShader::load(),
        }
    }

    pub fn tick(&mut self, map: &Map, round: u8, corpses: &EntityContainer<Corpse>) {
        let cfg = gore_config();
        if !cfg.enabled {
            self.droplets.clear();
            self.specks.clear();
            self.splats.clear();
            return;
        }

        // Splats whose corpse has gone.
        let mut i = 0;
        while i < self.splats.len() {
            let id = self.splats[i];
            let mut found = false;
            for corpse in corpses.inner.iter() {
                if corpse.id == id {
                    found = true;
                }
            }
            if found {
                i += 1;
            }
            else {
                self.splats.swap_remove(i);
                let mut j = 0;
                while j < self.droplets.len() {
                    if self.droplets[j].corpse == id {
                        self.droplets.swap_remove(j);
                    }
                    else {
                        j += 1;
                    }
                }
                let mut j = 0;
                while j < self.specks.len() {
                    if self.specks[j].corpse == id {
                        self.specks.swap_remove(j);
                    }
                    else {
                        j += 1;
                    }
                }
            }
        }

        // New corpses.
        for corpse in corpses.inner.iter() {
            if !self.splats.contains(&corpse.id) {
                self.splats.push(corpse.id);
                self.spawn(map, round, corpse);
            }
        }

        // Move, trail, grow and wobble.
        let mut trails = Vec::new();
        for droplet in self.droplets.iter_mut() {
            droplet.age += 1;
            let speed = droplet.vel.mag();
            if speed > 0.0 {
                droplet.pos = droplet.pos + droplet.vel;
                let friction = if on_ice(map, round, droplet.pos) { cfg.ice_friction } else { cfg.friction };
                droplet.vel = droplet.vel * friction;
                if droplet.vel.mag() < cfg.min_speed {
                    droplet.vel = V2::new(0.0, 0.0);
                }

                droplet.trail_t += 1;
                if cfg.trail_every > 0 && droplet.trail_t >= cfg.trail_every {
                    droplet.trail_t = 0;
                    trails.push((droplet.corpse, droplet.pos, droplet.size * cfg.trail_radius, droplet.phase + 1.0));
                }
            }

            let grow = if cfg.grow_ticks > 0.0 { (droplet.age as f32 / cfg.grow_ticks).min(1.0) } else { 1.0 };
            let settle = (-(droplet.age as f32) / cfg.wobble_ticks.max(1.0)).exp();
            let wobble = 1.0 + cfg.wobble * settle * (droplet.phase + droplet.age as f32 * cfg.wobble_rate).sin();
            droplet.radius = droplet.size * grow * wobble;
        }
        for (corpse, pos, size, phase) in trails {
            if self.droplets.len() < cfg.max_droplets as usize {
                self.droplets.push(Droplet { corpse, pos, vel: V2::new(0.0, 0.0), size, radius: 0.0, age: 0, phase, trail_t: 0 });
            }
        }

        for speck in self.specks.iter_mut() {
            if speck.vel.x == 0.0 && speck.vel.y == 0.0 {
                continue;
            }
            speck.pos = speck.pos + speck.vel;
            let friction = if on_ice(map, round, speck.pos) { cfg.ice_friction } else { cfg.speck_friction };
            speck.vel = speck.vel * friction;
            if speck.vel.mag() < cfg.min_speed {
                speck.vel = V2::new(0.0, 0.0);
            }
        }
    }

    // A corpse's splat: a pool under it and a spray, along the lane on a road (the way the car was going).
    fn spawn(&mut self, map: &Map, round: u8, corpse: &Corpse) {
        let cfg = gore_config();
        let center = corpse.pos + V2::new(4.0, 4.0);
        let rand = FroggyRand::from_hash((corpse.pos.x as i32, corpse.pos.y as i32, round));

        // +1 cars drive right, -1 left; 0 not on a road.
        let mut direction = 0.0;
        let row = (corpse.pos.y / 8.0).floor() as i32;
        if row < LEVEL_BOTTOM_ROW {
            if let RowType::Road(descr) = &map.get_row(round, row).row_type {
                direction = if descr.inverted { -1.0 } else { 1.0 };
            }
        }

        for i in 0..cfg.pool_count {
            let rand = rand.subrand(("pool", i));
            let angle = rand.gen_unit("angle") * std::f32::consts::TAU;
            let pos = center + V2::norm_from_angle(angle) * rand.gen_args("offset", cfg.pool_offset);
            self.add(corpse.id, pos, V2::new(0.0, 0.0), rand.gen_args("radius", cfg.pool_radius), rand.gen_unit("phase") * std::f32::consts::TAU);
        }

        let spray_count = rand.gen_args("spray_count", cfg.spray_count).round() as i32;
        for i in 0..spray_count {
            let rand = rand.subrand(("spray", i));
            let anywhere = direction == 0.0 || rand.gen_unit("anywhere") < cfg.spray_anywhere_chance;
            let (angle, speed) = if anywhere {
                (rand.gen_unit("angle") * std::f32::consts::TAU, rand.gen_args("speed", cfg.spray_anywhere_speed))
            }
            else {
                let base = if direction > 0.0 { 0.0 } else { std::f32::consts::PI };
                (base + (rand.gen_unit("angle") * 2.0 - 1.0) * cfg.spray_spread, rand.gen_args("speed", cfg.spray_speed))
            };
            let vel = V2::norm_from_angle(angle) * speed;
            self.add(corpse.id, center, vel, rand.gen_args("radius", cfg.spray_radius), rand.gen_unit("phase") * std::f32::consts::TAU);
        }

        self.spawn_specks(rand.subrand("specks"), corpse.id, center, direction);
    }

    // Specks, thrown from center like the spray (direction as there).
    fn spawn_specks(&mut self, rand: FroggyRand, corpse: i32, center: V2, direction: f32) {
        let cfg = gore_config();
        let count = rand.gen_args("speck_count", cfg.speck_count).round() as i32;
        for i in 0..count {
            let rand = rand.subrand(("speck", i));
            let anywhere = direction == 0.0 || rand.gen_unit("anywhere") < cfg.speck_anywhere_chance;
            let angle = if anywhere {
                rand.gen_unit("angle") * std::f32::consts::TAU
            }
            else {
                let base = if direction > 0.0 { 0.0 } else { std::f32::consts::PI };
                base + (rand.gen_unit("angle") * 2.0 - 1.0) * cfg.speck_spread
            };
            let along = V2::norm_from_angle(angle);
            let vel = along * rand.gen_args("speed", cfg.speck_speed);

            let mut dash = None;
            if rand.gen_unit("dash") < cfg.speck_dash_chance {
                if along.x.abs() >= along.y.abs() {
                    dash = Some((if along.x > 0.0 { -1 } else { 1 }, 0));
                }
                else {
                    dash = Some((0, if along.y > 0.0 { -1 } else { 1 }));
                }
            }
            let dark = rand.gen_unit("dark") < cfg.speck_dark_chance;
            if self.specks.len() < cfg.max_droplets as usize {
                self.specks.push(Speck { corpse, pos: center, vel, dash, dark });
            }
        }
    }

    fn add(&mut self, corpse: i32, pos: V2, vel: V2, size: f32, phase: f32) {
        if self.droplets.len() < gore_config().max_droplets as usize {
            self.droplets.push(Droplet { corpse, pos, vel, size, radius: 0.0, age: 0, phase, trail_t: 0 });
        }
    }

    pub fn active(&self) -> bool {
        gore_config().enabled && (!self.droplets.is_empty() || !self.specks.is_empty())
    }

    // The field, into its target: every droplet's bump, added. A prepass, before the main pass (and the heat
    // prepass, which draws the ground). camera is the main pass's.
    pub fn draw_field(&self, camera: raylib_sys::Camera2D) {
        if !self.active() {
            return;
        }
        let cfg = gore_config();
        let peak = (cfg.peak.clamp(0.0, 1.0) * 255.0) as u8;
        let tint = raylib_sys::Color { r: peak, g: peak, b: peak, a: 255 };
        let source = raylib_sys::Rectangle { x: 0.0, y: 0.0, width: KERNEL_SIZE as f32, height: KERNEL_SIZE as f32 };
        unsafe {
            raylib_sys::BeginTextureMode(self.field);
            raylib_sys::ClearBackground(crate::BLACK);
            raylib_sys::BeginMode2D(camera);
            raylib_sys::BeginBlendMode(raylib_sys::BlendMode::BLEND_ADDITIVE as i32);
            for droplet in self.droplets.iter() {
                let r = droplet.radius;
                if r <= 0.0 {
                    continue;
                }
                let dest = raylib_sys::Rectangle { x: droplet.pos.x - r, y: droplet.pos.y - r, width: r * 2.0, height: r * 2.0 };
                raylib_sys::DrawTexturePro(self.kernel, source, dest, raylib_sys::Vector2 { x: 0.0, y: 0.0 }, 0.0, tint);
            }
            raylib_sys::EndBlendMode();
            raylib_sys::EndMode2D();
            raylib_sys::EndTextureMode();
        }
    }

    // The blood, from the field, over the screen (in the main pass's camera, so camera_target is the screen's top
    // left in the world).
    pub fn draw(&self, camera_target: V2) {
        if !self.active() {
            return;
        }
        let cfg = gore_config();
        let x = camera_target.x;
        let y = camera_target.y;
        let size = SCREEN as f32;
        self.shader.begin(cfg, camera_target);
        unsafe {
            // Render textures are stored bottom up: the screen's top is v = 1.
            raylib_sys::rlSetTexture(self.field.texture.id);
            raylib_sys::rlBegin(raylib_sys::RL_QUADS as i32);
            raylib_sys::rlColor4ub(255, 255, 255, 255);
            raylib_sys::rlTexCoord2f(0.0, 1.0);
            raylib_sys::rlVertex2f(x, y);
            raylib_sys::rlTexCoord2f(0.0, 0.0);
            raylib_sys::rlVertex2f(x, y + size);
            raylib_sys::rlTexCoord2f(1.0, 0.0);
            raylib_sys::rlVertex2f(x + size, y + size);
            raylib_sys::rlTexCoord2f(1.0, 1.0);
            raylib_sys::rlVertex2f(x + size, y);
            raylib_sys::rlEnd();
            raylib_sys::rlSetTexture(0);
            raylib_sys::rlDrawRenderBatchActive();
            raylib_sys::EndShaderMode();
        }

        // The specks, over the blood.
        for speck in self.specks.iter() {
            let color = if speck.dark { *cfg.speck_dark_color } else { *cfg.speck_color };
            let x = speck.pos.x.floor() as i32;
            let y = speck.pos.y.floor() as i32;
            unsafe {
                raylib_sys::DrawRectangle(x, y, 1, 1, color);
                if let Some((dx, dy)) = speck.dash {
                    raylib_sys::DrawRectangle(x + dx, y + dy, 1, 1, color);
                }
            }
        }
    }
}

fn on_ice(map: &Map, round: u8, pos: V2) -> bool {
    let row = (pos.y / 8.0).floor() as i32;
    if row >= LEVEL_BOTTOM_ROW {
        return false;
    }
    match map.get_row(round, row).row_type {
        RowType::IcyRow(_) => true,
        _ => false,
    }
}

// One droplet's bump: white, with alpha (1 - d^2)^2 out to the edge.
fn load_kernel() -> raylib_sys::Texture2D {
    let mut pixels = Vec::with_capacity((KERNEL_SIZE * KERNEL_SIZE * 4) as usize);
    let half = KERNEL_SIZE as f32 / 2.0;
    for y in 0..KERNEL_SIZE {
        for x in 0..KERNEL_SIZE {
            let dx = (x as f32 + 0.5 - half) / half;
            let dy = (y as f32 + 0.5 - half) / half;
            let d2 = dx * dx + dy * dy;
            let falloff = if d2 < 1.0 { (1.0 - d2) * (1.0 - d2) } else { 0.0 };
            pixels.push(255);
            pixels.push(255);
            pixels.push(255);
            pixels.push((falloff * 255.0).round() as u8);
        }
    }
    unsafe {
        let image = raylib_sys::Image {
            data: pixels.as_mut_ptr().cast(),
            width: KERNEL_SIZE,
            height: KERNEL_SIZE,
            mipmaps: 1,
            format: raylib_sys::PixelFormat::PIXELFORMAT_UNCOMPRESSED_R8G8B8A8 as i32,
        };
        let texture = raylib_sys::LoadTextureFromImage(image);
        raylib_sys::SetTextureFilter(texture, raylib_sys::TextureFilter::TEXTURE_FILTER_BILINEAR as i32);
        texture
    }
}

struct GoreShader {
    shader: raylib_sys::Shader,
    loc_texel: i32,
    loc_threshold: i32,
    loc_edge_noise: i32,
    loc_world_origin: i32,
    loc_highlight: i32,
    loc_highlight_offset: i32,
    loc_body_color: i32,
    loc_rim_color: i32,
    loc_highlight_color: i32,
}

impl GoreShader {
    fn load() -> Self {
        let path = format!("{}/shaders/gore.fs", crate::resource_dir());
        let shader = unsafe { raylib_sys::LoadShader(std::ptr::null(), c_str_leaky(&path)) };
        if shader.id == unsafe { raylib_sys::rlGetShaderIdDefault() } || shader.locs.is_null() {
            err!("Could not load gore shader {}", path);
        }
        Self {
            shader,
            loc_texel: location(shader, "texel"),
            loc_threshold: location(shader, "threshold"),
            loc_edge_noise: location(shader, "edgeNoise"),
            loc_world_origin: location(shader, "worldOrigin"),
            loc_highlight: location(shader, "highlight"),
            loc_highlight_offset: location(shader, "highlightOffset"),
            loc_body_color: location(shader, "bodyColor"),
            loc_rim_color: location(shader, "rimColor"),
            loc_highlight_color: location(shader, "highlightColor"),
        }
    }

    fn begin(&self, cfg: &GoreConfig, camera_target: V2) {
        let texel = 1.0 / SCREEN as f32;
        unsafe {
            raylib_sys::BeginShaderMode(self.shader);
        }
        set_vec2(self.shader, self.loc_texel, [texel, texel]);
        set_float(self.shader, self.loc_threshold, cfg.threshold);
        set_float(self.shader, self.loc_edge_noise, cfg.edge_noise);
        set_vec2(self.shader, self.loc_world_origin, [camera_target.x.round(), camera_target.y.round()]);
        set_float(self.shader, self.loc_highlight, cfg.highlight);
        // In pixels, y down; the texture's v goes up.
        set_vec2(self.shader, self.loc_highlight_offset, [cfg.highlight_offset.x * texel, -cfg.highlight_offset.y * texel]);
        set_color(self.shader, self.loc_body_color, *cfg.body_color);
        set_color(self.shader, self.loc_rim_color, *cfg.rim_color);
        set_color(self.shader, self.loc_highlight_color, *cfg.highlight_color);
    }
}

fn location(shader: raylib_sys::Shader, name: &str) -> i32 {
    let loc = unsafe { raylib_sys::GetShaderLocation(shader, c_str_leaky(name)) };
    if loc == -1 {
        err!("Could not find '{}' in the gore shader", name);
    }
    loc
}

fn set_float(shader: raylib_sys::Shader, loc: i32, value: f32) {
    unsafe {
        raylib_sys::SetShaderValue(shader, loc, (&value as *const f32).cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_FLOAT as i32);
    }
}

fn set_vec2(shader: raylib_sys::Shader, loc: i32, values: [f32; 2]) {
    unsafe {
        raylib_sys::SetShaderValue(shader, loc, values.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC2 as i32);
    }
}

fn set_color(shader: raylib_sys::Shader, loc: i32, color: raylib_sys::Color) {
    let values = [color.r as f32 / 255.0, color.g as f32 / 255.0, color.b as f32 / 255.0, color.a as f32 / 255.0];
    unsafe {
        raylib_sys::SetShaderValue(shader, loc, values.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC4 as i32);
    }
}
