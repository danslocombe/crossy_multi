// Heat haze over roads: hot air bending what's behind it. A heat field on the CPU (one value per game pixel over the
// rows on screen, anchored to world rows like the water's grid) is stepped each tick: cars heat the air over them,
// more behind them (exhaust), road rows warm it a little everywhere; the heat rises, spreads and cools. The ground
// (the road's checker and markings, and the ground above the road) is drawn into its own target
// (Client::draw_heat_prepass), and the haze pass draws it back over the road and the rows above it, each pixel
// shifted sideways by a wave scaled by the heat there (resources/shaders/heat_haze.fs). Everything else draws on
// top, crisp, so it's the markings, the road's edges and the ground above that ripple behind passing cars.
//
// Drives off tick state only: captures are the same at any tick rate, and drawing changes nothing.

use std::mem::MaybeUninit;

use crossy_multi_core::{map::{Map, RowType}, math::V2};
use fields_iter::FieldsInspect;

use crate::{c_str_leaky, entities::Car};

#[derive(Debug, Default, FieldsInspect)]
pub struct HeatHazeConfig {
    pub enabled: bool,

    // Heat added per tick: over each car's body, behind a moving car over exhaust_px pixels (its exhaust), and over
    // every road pixel. Heat is capped at max_heat.
    pub car_heat: f32,
    pub exhaust_heat: f32,
    pub exhaust_px: f32,
    pub road_heat: f32,
    pub max_heat: f32,
    // Each tick: heat rises rise pixels (0 to 1), spreads to its neighbours by spread (0 to 0.25), and keeps cool of
    // itself.
    pub rise: f32,
    pub spread: f32,
    pub cool: f32,

    // Drawing: pixels of sideways shift per unit of heat, along a wave of wave_freq radians per pixel down the screen
    // that moves wave_speed radians a tick (upwards). The haze reaches above_rows rows above each road.
    pub shift_px: f32,
    pub wave_freq: f32,
    pub wave_speed: f32,
    pub above_rows: i32,
    // Shows the heat instead (red).
    pub debug_view: bool,
}

pub static mut g_heat_haze_config: MaybeUninit<HeatHazeConfig> = MaybeUninit::uninit();

pub fn heat_haze_config() -> &'static HeatHazeConfig {
    unsafe { g_heat_haze_config.assume_init_ref() }
}

const GRID_W: usize = 160;
// Rows of 8 pixels, from the row above the screen to past its bottom.
const GRID_ROWS: i32 = 24;
const GRID_H: usize = GRID_ROWS as usize * 8;

// The bottom of the level: rows from here down are never road (and the map must not be asked for them).
const LEVEL_BOTTOM_ROW: i32 = 20;

pub struct HeatHaze {
    shader: HazeShader,
    texture: raylib_sys::Texture2D,
    // The ground the haze bends, drawn by Client::draw_heat_prepass. Framebuffer sized.
    ground: raylib_sys::RenderTexture2D,

    round_id: u8,
    // World row of grid row 0.
    top_row: i32,
    // Per grid row of 8 pixels: is it road, and is it bent by the haze (road, or up to above_rows above a road, and
    // not water).
    road_rows: [bool; GRID_ROWS as usize],
    hazed_rows: [bool; GRID_ROWS as usize],
    rows_valid: bool,
    rows_above: i32,
    heat: Vec<f32>,
    // Last tick's car positions, in the map's order, to tell which way each is going.
    prev_cars: Vec<V2>,
}

impl HeatHaze {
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
        // The shader reads heat smoothly between grid pixels.
        unsafe { raylib_sys::SetTextureFilter(texture, raylib_sys::TextureFilter::TEXTURE_FILTER_BILINEAR as i32) };

        Self {
            shader: HazeShader::load(),
            texture,
            ground: unsafe { raylib_sys::LoadRenderTexture(160, 160) },
            round_id: u8::MAX,
            top_row: 0,
            road_rows: [false; GRID_ROWS as usize],
            hazed_rows: [false; GRID_ROWS as usize],
            rows_valid: false,
            rows_above: -1,
            heat: vec![0.0; GRID_W * GRID_H],
            prev_cars: Vec::new(),
        }
    }

    // Once per tick after the cars and camera. screen_y is the top row on screen.
    pub fn tick(&mut self, map: &Map, round_id: u8, screen_y: i32, cars: &[Car]) {
        let cfg = heat_haze_config();

        if round_id != self.round_id {
            self.round_id = round_id;
            self.heat.fill(0.0);
            self.prev_cars.clear();
            self.rows_valid = false;
        }
        if self.scroll_to(screen_y - 1) {
            self.rows_valid = false;
        }
        if cfg.above_rows != self.rows_above {
            self.rows_valid = false;
        }
        if !self.rows_valid {
            self.find_rows(map, round_id);
        }

        if !cfg.enabled {
            self.prev_cars.clear();
            return;
        }

        self.emit(cars);
        self.step();
    }

    // Which grid rows are road, and which the haze bends. Rows don't change once generated, so only when the grid
    // moves.
    fn find_rows(&mut self, map: &Map, round_id: u8) {
        let cfg = heat_haze_config();
        let mut water = [false; GRID_ROWS as usize];
        for r in 0..GRID_ROWS {
            let row = self.top_row + r;
            let row_type = if row < LEVEL_BOTTOM_ROW { Some(map.get_row(round_id, row).row_type) } else { None };
            self.road_rows[r as usize] = matches!(row_type, Some(RowType::Road(_)));
            water[r as usize] = match &row_type {
                Some(t) => crate::reflection::is_water(t),
                None => false,
            };
        }
        let above = cfg.above_rows.max(0);
        for r in 0..GRID_ROWS {
            let mut hazed = false;
            for k in 0..=above {
                let below = r + k;
                if below < GRID_ROWS && self.road_rows[below as usize] {
                    hazed = true;
                }
            }
            self.hazed_rows[r as usize] = hazed && !water[r as usize];
        }
        self.rows_valid = true;
        self.rows_above = cfg.above_rows;
    }

    // Moves the grid so row 0 is world row top_row, keeping what's still on it; new rows start cold. Whether it
    // moved.
    fn scroll_to(&mut self, top_row: i32) -> bool {
        let shift = top_row - self.top_row;
        self.top_row = top_row;
        if shift == 0 {
            return false;
        }
        if shift.abs() >= GRID_ROWS {
            self.heat.fill(0.0);
            return true;
        }
        let shift_px = shift as isize * 8;
        let mut new_heat = vec![0.0; GRID_W * GRID_H];
        for y in 0..GRID_H as isize {
            let old_y = y + shift_px;
            if old_y < 0 || old_y >= GRID_H as isize {
                continue;
            }
            let dst = y as usize * GRID_W;
            let src = old_y as usize * GRID_W;
            new_heat[dst..dst + GRID_W].copy_from_slice(&self.heat[src..src + GRID_W]);
        }
        self.heat = new_heat;
        true
    }

    fn add(&mut self, x: i32, y: i32, amount: f32) {
        let gy = y - self.top_row * 8;
        if x < 0 || x >= GRID_W as i32 || gy < 0 || gy >= GRID_H as i32 {
            return;
        }
        let i = gy as usize * GRID_W + x as usize;
        self.heat[i] += amount;
    }

    fn emit(&mut self, cars: &[Car]) {
        let cfg = heat_haze_config();

        // Road rows warm the air over them a little everywhere.
        if cfg.road_heat > 0.0 {
            for r in 0..GRID_ROWS as usize {
                if self.road_rows[r] {
                    let start = r * 8 * GRID_W;
                    for i in start..start + 8 * GRID_W {
                        self.heat[i] += cfg.road_heat;
                    }
                }
            }
        }

        // Each car heats the air over its body (the lower part of its sprite, about 20 by 8 pixels round its
        // position), and behind it if it's moving. Which way it's going: from last tick's position, matched by order;
        // one that jumped (wrapped round, or the list changed) counts as still.
        for (i, car) in cars.iter().enumerate() {
            let mut dx = 0.0;
            if let Some(prev) = self.prev_cars.get(i) {
                if prev.y == car.pos.y && (car.pos.x - prev.x).abs() < 8.0 {
                    dx = car.pos.x - prev.x;
                }
            }
            let cx = car.pos.x.floor() as i32;
            let cy = car.pos.y.floor() as i32;
            for y in (cy - 2)..(cy + 6) {
                for x in (cx - 10)..(cx + 10) {
                    self.add(x, y, cfg.car_heat);
                }
            }
            if dx != 0.0 && cfg.exhaust_px > 0.0 {
                let back = if dx > 0.0 { -1 } else { 1 };
                let len = cfg.exhaust_px.ceil() as i32;
                for k in 0..len {
                    let x = cx + back * (10 + k);
                    let fade = 1.0 - k as f32 / len as f32;
                    for y in (cy + 2)..(cy + 6) {
                        self.add(x, y, cfg.exhaust_heat * fade);
                    }
                }
            }
        }
        self.prev_cars.clear();
        for car in cars.iter() {
            self.prev_cars.push(car.pos);
        }
    }

    // Rise, spread, cool, cap.
    fn step(&mut self) {
        let cfg = heat_haze_config();
        let rise = cfg.rise.clamp(0.0, 1.0);
        let spread = cfg.spread.clamp(0.0, 0.25);
        let cool = cfg.cool.clamp(0.0, 1.0);
        let max_heat = cfg.max_heat.max(0.0);
        let w = GRID_W;
        let h = GRID_H;

        let mut next = vec![0.0; w * h];
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                // Rising: part of this cell's heat comes from the one below.
                let below = if y + 1 < h { self.heat[i + w] } else { 0.0 };
                let here = self.heat[i] * (1.0 - rise) + below * rise;
                next[i] = here;
            }
        }

        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let c = next[i];
                let l = if x > 0 { next[i - 1] } else { c };
                let r = if x + 1 < w { next[i + 1] } else { c };
                let u = if y > 0 { next[i - w] } else { c };
                let d = if y + 1 < h { next[i + w] } else { c };
                let v = c + spread * (l + r + u + d - 4.0 * c);
                self.heat[i] = (v * cool).min(max_heat);
            }
        }
    }

    // Where Client::draw_heat_prepass draws the ground the haze bends.
    pub fn ground_target(&self) -> raylib_sys::RenderTexture2D {
        self.ground
    }

    // Whether any row on screen is bent (so the prepass and pass have anything to do).
    pub fn active(&self) -> bool {
        if !heat_haze_config().enabled {
            return false;
        }
        for hazed in self.hazed_rows.iter() {
            if *hazed {
                return true;
            }
        }
        false
    }

    // The ground over the road and the rows above it, bent by the heat. Inside the main pass's BeginMode2D, straight
    // after the ground (before the water, which it mustn't draw over). camera_target is that camera's target; time
    // is VisualEffects::t.
    pub fn draw(&self, camera_target: V2, time: f32) {
        let cfg = heat_haze_config();
        if !self.active() {
            return;
        }

        unsafe {
            raylib_sys::UpdateTexture(self.texture, self.heat.as_ptr().cast());
        }

        let origin = V2::new(0.0, (self.top_row * 8) as f32) - camera_target;
        self.shader.begin(self, origin, time, cfg);
        unsafe {
            raylib_sys::rlSetTexture(self.ground.texture.id);
            raylib_sys::rlBegin(raylib_sys::RL_QUADS as i32);
            for r in 0..GRID_ROWS {
                if !self.hazed_rows[r as usize] {
                    continue;
                }
                let y0 = ((self.top_row + r) * 8) as f32;
                let y1 = y0 + 8.0;
                raylib_sys::rlColor4ub(255, 255, 255, 255);
                raylib_sys::rlTexCoord2f(0.0, 0.0);
                raylib_sys::rlVertex2f(-64.0, y0);
                raylib_sys::rlTexCoord2f(0.0, 1.0);
                raylib_sys::rlVertex2f(-64.0, y1);
                raylib_sys::rlTexCoord2f(1.0, 1.0);
                raylib_sys::rlVertex2f(224.0, y1);
                raylib_sys::rlTexCoord2f(1.0, 0.0);
                raylib_sys::rlVertex2f(224.0, y0);
            }
            raylib_sys::rlEnd();
            raylib_sys::rlSetTexture(0);
            raylib_sys::rlDrawRenderBatchActive();
            raylib_sys::EndShaderMode();
        }
    }
}

struct HazeShader {
    shader: raylib_sys::Shader,
    loc_heat: i32,
    loc_ground: i32,
    loc_screen_size: i32,
    loc_heat_origin: i32,
    loc_heat_size: i32,
    loc_time: i32,
    loc_shift_px: i32,
    loc_wave_freq: i32,
    loc_wave_speed: i32,
    loc_world_top: i32,
    loc_debug_view: i32,
}

impl HazeShader {
    fn load() -> Self {
        let path = format!("{}/shaders/heat_haze.fs", crate::resource_dir());
        let shader = unsafe { raylib_sys::LoadShader(std::ptr::null(), c_str_leaky(&path)) };
        if shader.id == unsafe { raylib_sys::rlGetShaderIdDefault() } || shader.locs.is_null() {
            err!("Could not load heat haze shader {}", path);
        }
        Self {
            shader,
            loc_heat: location(shader, "heat"),
            loc_ground: location(shader, "ground"),
            loc_screen_size: location(shader, "screen_size"),
            loc_heat_origin: location(shader, "heat_origin"),
            loc_heat_size: location(shader, "heat_size"),
            loc_time: location(shader, "time"),
            loc_shift_px: location(shader, "shift_px"),
            loc_wave_freq: location(shader, "wave_freq"),
            loc_wave_speed: location(shader, "wave_speed"),
            loc_world_top: location(shader, "world_top"),
            loc_debug_view: location(shader, "debug_view"),
        }
    }

    fn begin(&self, haze: &HeatHaze, origin: V2, time: f32, cfg: &HeatHazeConfig) {
        unsafe {
            raylib_sys::BeginShaderMode(self.shader);
            // After BeginShaderMode: raylib forgets bound samplers whenever it flushes a batch.
            raylib_sys::SetShaderValueTexture(self.shader, self.loc_heat, haze.texture);
            raylib_sys::SetShaderValueTexture(self.shader, self.loc_ground, haze.ground.texture);
        }
        set_vec2(self.shader, self.loc_screen_size, 160.0, 160.0);
        set_vec2(self.shader, self.loc_heat_origin, origin.x, origin.y);
        set_vec2(self.shader, self.loc_heat_size, GRID_W as f32, GRID_H as f32);
        set_float(self.shader, self.loc_time, time);
        set_float(self.shader, self.loc_shift_px, cfg.shift_px);
        set_float(self.shader, self.loc_wave_freq, cfg.wave_freq);
        set_float(self.shader, self.loc_wave_speed, cfg.wave_speed);
        set_float(self.shader, self.loc_world_top, (haze.top_row * 8) as f32);
        let debug = if cfg.debug_view { 1 } else { 0 };
        unsafe {
            raylib_sys::SetShaderValue(self.shader, self.loc_debug_view, (&debug as *const i32).cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_INT as i32);
        }
    }
}

fn location(shader: raylib_sys::Shader, name: &str) -> i32 {
    let loc = unsafe { raylib_sys::GetShaderLocation(shader, c_str_leaky(name)) };
    if loc == -1 {
        err!("Could not find '{}' in the heat haze shader", name);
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
