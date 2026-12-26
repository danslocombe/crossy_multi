// Shared 2D stable-fluids air field (Stam), used by road air (road_air.rs) and fire biome air (fire_biome.rs).
//
// A field is a small grid covering a band of world rows, with velocity (u, v), a scalar (road fumes or fire
// smoke), temperature and pressure. Per tick: sources are added by the caller, then step() applies buoyancy,
// vorticity confinement, velocity self-advection, pressure projection (sides and top open, bottom a wall) and
// scalar/temperature advection with damping.
//
// Drawing: the scalar in solid bands (road_air.fs, with the caller's bands/colours) and heat shimmer bending a
// ground render target (heat_haze.fs). AirRenderer owns both shaders and one framebuffer-sized ground target.

use crossy_multi_core::math::V2;

use crate::c_str_leaky;

pub struct AirField {
    // Grid top in world pixels, size in cells, pixels per cell.
    pub grid_top: f32,
    pub w: usize,
    pub h: usize,
    pub cell: f32,
    // Per cell. Velocity in cells a tick.
    pub u: Vec<f32>,
    pub v: Vec<f32>,
    pub scalar: Vec<f32>,
    pub temperature: Vec<f32>,
    // Pressure, kept from tick to tick so each tick's passes start close to the answer.
    pub pressure: Vec<f32>,
    // Scratch, reused every step instead of allocated.
    scratch_a: Vec<f32>,
    scratch_b: Vec<f32>,
    divergence: Vec<f32>,
    pressure_next: Vec<f32>,
    curl: Vec<f32>,
    pub scalar_texture: raylib_sys::Texture2D,
    pub temperature_texture: raylib_sys::Texture2D,
}

impl Drop for AirField {
    fn drop(&mut self) {
        unsafe {
            raylib_sys::UnloadTexture(self.scalar_texture);
            raylib_sys::UnloadTexture(self.temperature_texture);
        }
    }
}

fn load_field_texture(w: usize, h: usize) -> raylib_sys::Texture2D {
    let mut zeros = vec![0.0f32; w * h];
    let image = raylib_sys::Image {
        data: zeros.as_mut_ptr() as *mut std::ffi::c_void,
        width: w as i32,
        height: h as i32,
        mipmaps: 1,
        format: raylib_sys::PixelFormat::PIXELFORMAT_UNCOMPRESSED_R32 as i32,
    };
    unsafe {
        let texture = raylib_sys::LoadTextureFromImage(image);
        raylib_sys::SetTextureFilter(texture, raylib_sys::TextureFilter::TEXTURE_FILTER_BILINEAR as i32);
        texture
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AirStepConfig {
    pub buoyancy: f32,
    pub vorticity: f32,
    pub pressure_iterations: i32,
    pub velocity_keep: f32,
    pub scalar_keep: f32,
    pub temperature_keep: f32,
}

impl AirField {
    // rows: total world rows covered, starting at grid_top. cell_px is clamped 1..4; width is always 160 pixels.
    pub fn new(grid_top: f32, rows: i32, cell_px: i32) -> Self {
        let cell_px = cell_px.clamp(1, 4);
        let w = (160 / cell_px) as usize;
        let h = ((rows * 8) / cell_px).max(1) as usize;
        let n = w * h;
        Self {
            grid_top,
            w,
            h,
            cell: cell_px as f32,
            u: vec![0.0; n],
            v: vec![0.0; n],
            scalar: vec![0.0; n],
            temperature: vec![0.0; n],
            pressure: vec![0.0; n],
            scratch_a: vec![0.0; n],
            scratch_b: vec![0.0; n],
            divergence: vec![0.0; n],
            pressure_next: vec![0.0; n],
            curl: vec![0.0; n],
            scalar_texture: load_field_texture(w, h),
            temperature_texture: load_field_texture(w, h),
        }
    }

    // The cells whose centres are in the world rectangle (x0, y0) to (x1, y1), as (x range, y range).
    pub fn cells_in(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let cx0 = ((x0 / self.cell) - 0.5).ceil().max(0.0) as usize;
        let cx1 = (((x1 / self.cell) - 0.5).floor() + 1.0).clamp(0.0, self.w as f32) as usize;
        let cy0 = (((y0 - self.grid_top) / self.cell) - 0.5).ceil().max(0.0) as usize;
        let cy1 = ((((y1 - self.grid_top) / self.cell) - 0.5).floor() + 1.0).clamp(0.0, self.h as f32) as usize;
        (cx0..cx1.max(cx0), cy0..cy1.max(cy0))
    }

    // Cells under a moving body take its velocity (u, v, cells a tick) by drag.
    pub fn drag(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, u: f32, v: f32, drag: f32) {
        let (xs, ys) = self.cells_in(x0, y0, x1, y1);
        for cy in ys {
            for cx in xs.clone() {
                let i = cy * self.w + cx;
                self.u[i] += (u - self.u[i]) * drag;
                self.v[i] += (v - self.v[i]) * drag;
            }
        }
    }

    pub fn add(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, scalar: f32, heat: f32, u: f32) {
        let (xs, ys) = self.cells_in(x0, y0, x1, y1);
        for cy in ys {
            for cx in xs.clone() {
                let i = cy * self.w + cx;
                self.scalar[i] += scalar;
                self.temperature[i] += heat;
                self.u[i] += u;
            }
        }
    }

    pub fn add_v(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, v: f32) {
        let (xs, ys) = self.cells_in(x0, y0, x1, y1);
        for cy in ys {
            for cx in xs.clone() {
                let i = cy * self.w + cx;
                self.v[i] += v;
            }
        }
    }

    // Pulls the air within radius pixels of a world point towards velocity (u, v, cells a tick) by drag at the centre,
    // fading to nothing at the edge.
    pub fn drag_round(&mut self, center: V2, radius: f32, u: f32, v: f32, drag: f32) {
        if radius <= 0.0 {
            return;
        }
        let (xs, ys) = self.cells_in(center.x - radius, center.y - radius, center.x + radius, center.y + radius);
        for cy in ys {
            for cx in xs.clone() {
                let p = V2::new((cx as f32 + 0.5) * self.cell, self.grid_top + (cy as f32 + 0.5) * self.cell);
                let d = p.dist(center);
                if d < radius {
                    let i = cy * self.w + cx;
                    let k = drag * (1.0 - d / radius);
                    self.u[i] += (u - self.u[i]) * k;
                    self.v[i] += (v - self.v[i]) * k;
                }
            }
        }
    }

    // Pushes the air out from a world point, falling off to nothing at radius pixels.
    pub fn push_out(&mut self, center: V2, push: f32, radius: f32) {
        if radius <= 0.0 {
            return;
        }
        let (xs, ys) = self.cells_in(center.x - radius, center.y - radius, center.x + radius, center.y + radius);
        for cy in ys {
            for cx in xs.clone() {
                let p = V2::new((cx as f32 + 0.5) * self.cell, self.grid_top + (cy as f32 + 0.5) * self.cell);
                let away = p - center;
                let d = away.mag();
                if d > 0.01 && d < radius {
                    let i = cy * self.w + cx;
                    let f = away.norm() * (push * (1.0 - d / radius));
                    self.u[i] += f.x;
                    self.v[i] += f.y;
                }
            }
        }
    }

    // Whether a world y is in the grid.
    pub fn contains_y(&self, y: f32) -> bool {
        y >= self.grid_top && y < self.grid_top + self.h as f32 * self.cell
    }

    // Apply the solver once, after the caller has added its sources and wind.
    pub fn step(&mut self, cfg: &AirStepConfig) {
        let w = self.w;
        let h = self.h;

        for i in 0..w * h {
            self.v[i] -= cfg.buoyancy * self.temperature[i];
        }

        if cfg.vorticity > 0.0 {
            self.confine_vorticity(cfg.vorticity);
        }

        // Advect velocity by itself (from copies, since it's read while it's written).
        self.scratch_a.copy_from_slice(&self.u);
        self.scratch_b.copy_from_slice(&self.v);
        advect(&mut self.u, &self.scratch_a, &self.scratch_a, &self.scratch_b, w, h);
        advect(&mut self.v, &self.scratch_b, &self.scratch_a, &self.scratch_b, w, h);

        self.project(cfg.pressure_iterations.clamp(0, 64) as usize);

        self.scratch_a.copy_from_slice(&self.scalar);
        advect(&mut self.scalar, &self.scratch_a, &self.u, &self.v, w, h);
        self.scratch_a.copy_from_slice(&self.temperature);
        advect(&mut self.temperature, &self.scratch_a, &self.u, &self.v, w, h);

        let velocity_keep = cfg.velocity_keep.clamp(0.0, 1.0);
        let scalar_keep = cfg.scalar_keep.clamp(0.0, 1.0);
        let temperature_keep = cfg.temperature_keep.clamp(0.0, 1.0);
        for i in 0..w * h {
            self.u[i] *= velocity_keep;
            self.v[i] *= velocity_keep;
            self.scalar[i] = (self.scalar[i] * scalar_keep).min(4.0);
            self.temperature[i] = (self.temperature[i] * temperature_keep).min(4.0);
        }
    }

    // Makes the velocity divergence free: the air doesn't bunch up or empty out, it goes round. The sides and top
    // are open (pressure 0 beyond them: air leaves the screen, and hot air rises out of the top); the bottom is a
    // wall.
    fn project(&mut self, iterations: usize) {
        let w = self.w;
        let h = self.h;
        let div = &mut self.divergence;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let ur = if x + 1 < w { self.u[i + 1] } else { self.u[i] };
                let ul = if x > 0 { self.u[i - 1] } else { self.u[i] };
                let vd = if y + 1 < h { self.v[i + w] } else { 0.0 };
                let vu = if y > 0 { self.v[i - w] } else { self.v[i] };
                div[i] = -0.5 * (ur - ul + vd - vu);
            }
        }

        let p = &mut self.pressure;
        let next = &mut self.pressure_next;
        for _ in 0..iterations {
            for y in 0..h {
                for x in 0..w {
                    let i = y * w + x;
                    let pl = if x > 0 { p[i - 1] } else { 0.0 };
                    let pr = if x + 1 < w { p[i + 1] } else { 0.0 };
                    let pu = if y > 0 { p[i - w] } else { 0.0 };
                    let pd = if y + 1 < h { p[i + w] } else { p[i] };
                    next[i] = (div[i] + pl + pr + pu + pd) * 0.25;
                }
            }
            std::mem::swap(p, next);
        }
        let p = &self.pressure;

        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let pl = if x > 0 { p[i - 1] } else { 0.0 };
                let pr = if x + 1 < w { p[i + 1] } else { 0.0 };
                let pu = if y > 0 { p[i - w] } else { 0.0 };
                let pd = if y + 1 < h { p[i + w] } else { p[i] };
                self.u[i] -= 0.5 * (pr - pl);
                self.v[i] -= 0.5 * (pd - pu);
            }
        }
        for x in 0..w {
            self.v[(h - 1) * w + x] = self.v[(h - 1) * w + x].min(0.0);
        }
    }

    // Puts back the swirl that the coarse grid and advection smear out: a push round each eddy's centre.
    fn confine_vorticity(&mut self, strength: f32) {
        let w = self.w;
        let h = self.h;
        if w < 3 || h < 3 {
            return;
        }
        let curl = &mut self.curl;
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                curl[i] = 0.5 * ((self.v[i + 1] - self.v[i - 1]) - (self.u[i + w] - self.u[i - w]));
            }
        }
        for y in 2..h.saturating_sub(2) {
            for x in 2..w.saturating_sub(2) {
                let i = y * w + x;
                let nx = 0.5 * (curl[i + 1].abs() - curl[i - 1].abs());
                let ny = 0.5 * (curl[i + w].abs() - curl[i - w].abs());
                let len = (nx * nx + ny * ny).sqrt() + 1e-5;
                let (nx, ny) = (nx / len, ny / len);
                self.u[i] += strength * ny * curl[i];
                self.v[i] -= strength * nx * curl[i];
            }
        }
    }

    pub fn upload(&self) {
        unsafe {
            raylib_sys::UpdateTexture(self.scalar_texture, self.scalar.as_ptr().cast());
            raylib_sys::UpdateTexture(self.temperature_texture, self.temperature.as_ptr().cast());
        }
    }
}

// field carried along by the velocity (u, v), into out: each cell takes what was one tick upstream
// (semi-Lagrangian).
fn advect(out: &mut [f32], field: &[f32], u: &[f32], v: &[f32], w: usize, h: usize) {
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let sx = x as f32 - u[i];
            let sy = y as f32 - v[i];
            out[i] = sample(field, w, h, sx, sy);
        }
    }
}

// Bilinear, clamped to the grid.
fn sample(field: &[f32], w: usize, h: usize, x: f32, y: f32) -> f32 {
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let a = field[y0 * w + x0] * (1.0 - fx) + field[y0 * w + x1] * fx;
    let b = field[y1 * w + x0] * (1.0 - fx) + field[y1 * w + x1] * fx;
    a * (1.0 - fy) + b * fy
}

pub struct HazeDrawConfig {
    pub shift_px: f32,
    pub wave_freq: f32,
    pub wave_speed: f32,
    pub debug_view: bool,
}

pub struct FumesDrawConfig {
    pub bands: [f32; 3],
    pub colors: [raylib_sys::Color; 3],
    pub debug_view: bool,
}

pub struct AirRenderer {
    fumes_shader: FumesShader,
    haze_shader: HazeShader,
    ground: raylib_sys::RenderTexture2D,
}

impl AirRenderer {
    // shader_file: "road_air.fs" for solid banded fumes, "fire_smoke.fs" for soft-edged smoke.
    pub fn load(shader_file: &str) -> Self {
        Self {
            fumes_shader: FumesShader::load(shader_file),
            haze_shader: HazeShader::load(),
            ground: unsafe { raylib_sys::LoadRenderTexture(160, 160) },
        }
    }

    pub fn ground_target(&self) -> raylib_sys::RenderTexture2D {
        self.ground
    }

    // The ground over the field's rows, bent by the temperature. Inside the main pass's BeginMode2D, straight after
    // the ground. hazed_rows is per 8px world row of the grid.
    pub fn draw_haze(&self, field: &AirField, hazed_rows: &[bool], cfg: &HazeDrawConfig, camera_target: V2, time: f32) {
        field.upload();
        let origin = V2::new(0.0, field.grid_top) - camera_target;
        self.haze_shader.begin(field, self.ground, origin, time, cfg);
        unsafe {
            raylib_sys::rlSetTexture(self.ground.texture.id);
            raylib_sys::rlBegin(raylib_sys::RL_QUADS as i32);
            for (r, hazed) in hazed_rows.iter().enumerate() {
                if *hazed {
                    let y0 = field.grid_top + (r * 8) as f32;
                    draw_quad(y0, y0 + 8.0);
                }
            }
            raylib_sys::rlEnd();
            raylib_sys::rlSetTexture(0);
            raylib_sys::rlDrawRenderBatchActive();
            raylib_sys::EndShaderMode();
        }
    }

    // The scalar over the field (fumes/smoke), before entities so cars and players draw on top. Inside BeginMode2D.
    pub fn draw_fumes(&self, field: &AirField, cfg: &FumesDrawConfig, camera_target: V2) {
        field.upload();
        let origin = V2::new(0.0, field.grid_top) - camera_target;
        self.fumes_shader.begin(field, origin, cfg);
        unsafe {
            raylib_sys::rlSetTexture(field.scalar_texture.id);
            raylib_sys::rlBegin(raylib_sys::RL_QUADS as i32);
            draw_quad(field.grid_top, field.grid_top + field.h as f32 * field.cell);
            raylib_sys::rlEnd();
            raylib_sys::rlSetTexture(0);
            raylib_sys::rlDrawRenderBatchActive();
            raylib_sys::EndShaderMode();
        }
    }
}

// A full-width quad from y0 to y1 (world pixels).
unsafe fn draw_quad(y0: f32, y1: f32) { unsafe {
    raylib_sys::rlColor4ub(255, 255, 255, 255);
    raylib_sys::rlTexCoord2f(0.0, 0.0);
    raylib_sys::rlVertex2f(-64.0, y0);
    raylib_sys::rlTexCoord2f(0.0, 1.0);
    raylib_sys::rlVertex2f(-64.0, y1);
    raylib_sys::rlTexCoord2f(1.0, 1.0);
    raylib_sys::rlVertex2f(224.0, y1);
    raylib_sys::rlTexCoord2f(1.0, 0.0);
    raylib_sys::rlVertex2f(224.0, y0);
}}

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
        let shader = load_shader("heat_haze.fs");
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

    fn begin(&self, field: &AirField, ground: raylib_sys::RenderTexture2D, origin: V2, time: f32, cfg: &HazeDrawConfig) {
        unsafe {
            raylib_sys::BeginShaderMode(self.shader);
            raylib_sys::SetShaderValueTexture(self.shader, self.loc_heat, field.temperature_texture);
            raylib_sys::SetShaderValueTexture(self.shader, self.loc_ground, ground.texture);
        }
        set_vec2(self.shader, self.loc_screen_size, 160.0, 160.0);
        set_vec2(self.shader, self.loc_heat_origin, origin.x, origin.y);
        set_vec2(self.shader, self.loc_heat_size, field.w as f32 * field.cell, field.h as f32 * field.cell);
        set_float(self.shader, self.loc_time, time);
        set_float(self.shader, self.loc_shift_px, cfg.shift_px);
        set_float(self.shader, self.loc_wave_freq, cfg.wave_freq);
        set_float(self.shader, self.loc_wave_speed, cfg.wave_speed);
        set_float(self.shader, self.loc_world_top, field.grid_top);
        set_int(self.shader, self.loc_debug_view, if cfg.debug_view { 1 } else { 0 });
    }
}

struct FumesShader {
    shader: raylib_sys::Shader,
    loc_fumes: i32,
    loc_temperature: i32,
    loc_screen_size: i32,
    loc_origin: i32,
    loc_size: i32,
    loc_bands: i32,
    loc_band_colors: i32,
    loc_debug_view: i32,
}

impl FumesShader {
    fn load(file: &str) -> Self {
        let shader = load_shader(file);
        Self {
            shader,
            loc_fumes: location(shader, "fumes"),
            loc_temperature: location(shader, "temperature"),
            loc_screen_size: location(shader, "screen_size"),
            loc_origin: location(shader, "origin"),
            loc_size: location(shader, "size"),
            loc_bands: location(shader, "bands"),
            loc_band_colors: location(shader, "band_colors"),
            loc_debug_view: location(shader, "debug_view"),
        }
    }

    fn begin(&self, field: &AirField, origin: V2, cfg: &FumesDrawConfig) {
        unsafe {
            raylib_sys::BeginShaderMode(self.shader);
            raylib_sys::SetShaderValueTexture(self.shader, self.loc_fumes, field.scalar_texture);
            raylib_sys::SetShaderValueTexture(self.shader, self.loc_temperature, field.temperature_texture);
        }
        set_vec2(self.shader, self.loc_screen_size, 160.0, 160.0);
        set_vec2(self.shader, self.loc_origin, origin.x, origin.y);
        set_vec2(self.shader, self.loc_size, field.w as f32 * field.cell, field.h as f32 * field.cell);
        let mut band_colors = [0.0f32; 12];
        for (k, c) in cfg.colors.iter().enumerate() {
            band_colors[k * 4] = c.r as f32 / 255.0;
            band_colors[k * 4 + 1] = c.g as f32 / 255.0;
            band_colors[k * 4 + 2] = c.b as f32 / 255.0;
            band_colors[k * 4 + 3] = c.a as f32 / 255.0;
        }
        unsafe {
            raylib_sys::SetShaderValue(self.shader, self.loc_bands, cfg.bands.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC3 as i32);
            raylib_sys::SetShaderValueV(self.shader, self.loc_band_colors, band_colors.as_ptr().cast(), raylib_sys::ShaderUniformDataType::SHADER_UNIFORM_VEC4 as i32, 3);
        }
        set_int(self.shader, self.loc_debug_view, if cfg.debug_view { 1 } else { 0 });
    }
}

fn load_shader(file: &str) -> raylib_sys::Shader {
    let path = format!("{}/shaders/{}", crate::resource_dir(), file);
    let shader = unsafe { raylib_sys::LoadShader(std::ptr::null(), c_str_leaky(&path)) };
    if shader.id == unsafe { raylib_sys::rlGetShaderIdDefault() } || shader.locs.is_null() {
        err!("Could not load shader {}", path);
    }
    shader
}

fn location(shader: raylib_sys::Shader, name: &str) -> i32 {
    let loc = unsafe { raylib_sys::GetShaderLocation(shader, c_str_leaky(name)) };
    if loc == -1 {
        err!("Could not find '{}' in an air shader", name);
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
