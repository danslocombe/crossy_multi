// Copied from Crunda directly.
// TODO some internal package managing?

use crossy_multi_core::math::V2;

use crate::to_vector2;
use froggy_rand::FroggyRand;
use fields_iter::FieldsInspect;
use std::mem::MaybeUninit;

// Cloth and rope simulation for the title curtains and the raft's flag and sail.
#[derive(Debug, Default, FieldsInspect)]
pub struct RopeConfig {
    // Velocity kept per tick.
    pub friction: f32,
    // Constraint relaxation passes per tick; more is stiffer.
    pub constraint_iterations: usize,

    // Gusty wind (tick_wind): the fraction kept per tick, and the chance per tick of a gust either way.
    pub wind_decay: f32,
    pub wind_gust_chance: f32,
    pub wind_gust: f32,
    // Sideways force per unit of wind, and the constant downward pull.
    pub wind_force: f32,
    pub gravity: f32,
    // Wind against the raft's motion, per pixel moved.
    pub raft_motion_wind: f32,
}

pub static mut g_rope_config: MaybeUninit<RopeConfig> = MaybeUninit::uninit();

pub fn rope_config() -> &'static RopeConfig {
    unsafe { g_rope_config.assume_init_ref() }
}

// One tick of the gusty wind blowing the title curtains and the raft's cloth.
pub fn tick_wind(wind_norm: f32, rand: FroggyRand) -> f32 {
    let cfg = rope_config();
    let mut wind = wind_norm * cfg.wind_decay;
    if rand.gen_unit(0) < cfg.wind_gust_chance {
        if rand.gen_unit(1) < 0.5 {
            wind += cfg.wind_gust;
        }
        else {
            wind -= cfg.wind_gust;
        }
    }

    wind
}

pub fn wind_force(wind_norm: f32) -> Force {
    let cfg = rope_config();
    Force::Constant(V2::new(wind_norm * cfg.wind_force, cfg.gravity))
}

#[derive(Default)]
pub struct RopeWorld {
    pub nodes: Vec<RopeNode>,
    pub ropes: Vec<Rope>,
    pub colliders: Vec<Collider>,
    pub forces: Vec<Force>,
}

impl RopeWorld {
    #[inline]
    pub fn add_node_p(&mut self, p: V2) -> usize {
        self.nodes.push(RopeNode::new(p.x, p.y));
        self.nodes.len() - 1
    }

    pub fn add_node(&mut self, x: f32, y: f32) -> usize {
        self.nodes.push(RopeNode::new(x, y));
        self.nodes.len() - 1
    }

    pub fn add_rope(&mut self, from: usize, to: usize) -> usize {
        debug_assert!(from < self.nodes.len());
        debug_assert!(to < self.nodes.len());
        debug_assert!(from != to);

        self.ropes.push(Rope::new(from, to, &self));
        self.ropes.len() - 1
    }

    #[inline]
    pub fn get_node(&self, id: usize) -> &RopeNode {
        &self.nodes[id]
    }

    #[inline]
    pub fn get_node_mut(&mut self, id: usize) -> &mut RopeNode {
        &mut self.nodes[id]
    }

    pub fn get_rope(&self, id: usize) -> &Rope {
        &self.ropes[id]
    }

    pub fn get_rope_mut(&mut self, id: usize) -> &mut Rope {
        &mut self.ropes[id]
    }

    // Done here due to borrow pain
    fn tick_rope(&mut self, rope_id: usize) {
        let rope = &self.ropes[rope_id];

        if (rope.broken) {
            return;
        }

        let from_0 = self.nodes[rope.from].clone();
        let to_0 = self.nodes[rope.to].clone();

        // Nodes on top of each other have no direction to push apart along, and
        // project_dist_towards would divide by zero; one NaN spreads through every
        // rope it touches and the cloth stops drawing for good. Leave it for a tick.
        if from_0.pos.dist2(to_0.pos) < MIN_ROPE_DIST2 {
            return;
        }

        let centre = from_0.pos + (to_0.pos - from_0.pos) * 0.5;

        // TODO trying to get ropes to break?
        ////let dist = from_0.pos.sub(to_0.pos).mag();
        ////if (dist > rope.length * 1.5) {
        ////  // Break!
        ////  self.ropes[rope_id].broken = true;
        ////  return;
        ////}

        let half_len = rope.length / 2.0;

        match (from_0.node_type, to_0.node_type) {
            (NodeType::Fixed, NodeType::Fixed) => {
                // Nothing to do, both ends fixed
                return;
            }
            // @FIXME A rope to a pinned node only fixes half its stretch per pass:
            // the free end goes half_len past the midpoint, (d + L) / 2 from the pin
            // instead of L. With constraint_iterations passes the error shrinks by
            // 2^iterations, but ropes at the pins (curtain tops, flag pole, sail corners)
            // are softer than the rest. The fix is
            // `from_0.pos.project_dist_towards(to_0.pos, rope.length)` (and the mirror
            // below); it changes the look, so it's left until someone decides they want it.
            // Crunda's rope.rs has the same code.
            (NodeType::Fixed, NodeType::Free) => {
                self.nodes[rope.to].pos = centre.project_dist_towards(to_0.pos, half_len);
            }
            (NodeType::Free, NodeType::Fixed) => {
                self.nodes[rope.from].pos = centre.project_dist_towards(from_0.pos, half_len);
            }
            _ => {
                self.nodes[rope.from].pos = centre.project_dist_towards(from_0.pos, half_len);
                self.nodes[rope.to].pos = centre.project_dist_towards(to_0.pos, half_len);
            }
        }
    }

    pub fn tick(&mut self, dt_norm: f32) {
        for node in &mut self.nodes {
            node.tick(&self.forces, dt_norm);
        }

        for _ in 0..rope_config().constraint_iterations {
            for rid in 0..self.ropes.len() {
                self.tick_rope(rid);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeType {
    Fixed,
    Free,
}

#[derive(Debug, Clone)]
pub struct RopeNode {
    pub node_type: NodeType,
    pub pos: V2,
    prev_pos: V2,
}

impl RopeNode {
    fn new(x: f32, y: f32) -> Self {
        Self {
            node_type: NodeType::Free,
            pos: V2::new(x, y),
            prev_pos: V2::new(x, y),
        }
    }

    // Road Toads: keeps only k of the node's velocity, for drag beyond RopeConfig's friction (weeds in water).
    pub fn damp(&mut self, k: f32) {
        self.prev_pos = self.pos - (self.pos - self.prev_pos) * k;
    }

    fn tick(&mut self, forces: &[Force], _dt_norm: f32) {
        if (self.node_type == NodeType::Fixed) {
            return;
        }

        //let mut vel = self.pos.sub(self.prev_pos).mult(dt_norm);
        let mut vel = self.pos - self.prev_pos;

        vel = vel.mult(rope_config().friction);

        for force in forces {
            match force {
                Force::Constant(f) => vel += *f,
            }
        }

        self.prev_pos = self.pos;
        //self.pos = self.pos.add(vel.mult(dt_norm));
        self.pos += vel;
    }
}

#[derive(Copy, Clone, Debug)]
pub struct Rope {
    pub from: usize,
    pub to: usize,
    length: f32,
    pub broken: bool,
}

impl Rope {
    fn new(from: usize, to: usize, world: &RopeWorld) -> Self {
        let length = world.get_node(from).pos.dist(world.get_node(to).pos);
        Self {
            from,
            to,
            length,
            broken: false,
        }
    }
}

pub struct Collider {}

// Squared distance below which a rope's two nodes count as on top of each other.
const MIN_ROPE_DIST2: f32 = 1e-6;

// Added to every free node's velocity each tick. Crunda also has InverseSquare
// (grass, player) and Swept (cutscenes); add variants here if they're ever needed.
#[derive(Debug, Clone, Copy)]
pub enum Force {
    Constant(V2),
}

#[derive(Default)]
pub struct Lattice {
    pub grid: Vec<Vec<usize>>,
}

impl Lattice {
    pub fn create_rectangle(rope_world: &mut RopeWorld, node_width: usize, node_height: usize, p_base: V2, world_width: f32, world_height: f32) -> Self {
        let mut grid: Vec<Vec<usize>> = Vec::new();
        for y in 0..node_height {
            let p = p_base + V2::new(0.0, world_height * ((y as f32) * 1.0/(node_height as f32)));

            let mut row = Vec::new();
            for x in 0..node_width {
                let p = p + V2::new(world_width * ((x as f32) * 1.0/((node_width - 1) as f32)), 0.0);
                let id = rope_world.add_node_p(p);
                row.push(id);

                let id = *row.last().unwrap();

                if y > 0 {
                    let above = grid[y - 1][x];
                    rope_world.add_rope(above, id);
                }

                if x > 0 {
                    let left = row[row.len() - 2];
                    rope_world.add_rope(left, id);
                }
            }

            grid.push(row);
        }

        Self {
            grid,
        }
    }

    pub fn create_triangle(rope_world: &mut RopeWorld, node_width: usize, node_height: usize, p_base: V2, world_width: f32, world_height: f32) -> Self {
        let mut grid: Vec<Vec<usize>> = Vec::new();

        for y in 0..node_height {
            let p = p_base + V2::new(0.0, world_height * ((y as f32) * 1.0/((node_height) as f32)));
            let mut row = Vec::new();
            for x in 0..=y {
                let p = p + V2::new(world_width * (-(x as f32) * 1.0/((node_width - 1) as f32)), 0.0);
                let id = rope_world.add_node_p(p);

                row.push(id);

                if y > 0 {
                    if (x < grid[y - 1].len()) {
                        let above = grid[y - 1][x];
                        rope_world.add_rope(above, id);
                    }
                    else {
                        // Triangular
                        let above = *grid[y - 1].last().unwrap();
                        rope_world.add_rope(above, id);
                    }
                }

                if x > 0 {
                    let left = row[row.len() - 2];
                    rope_world.add_rope(left, id);
                }
            }

            grid.push(row);
        }

        Self {
            grid,
        }
    }

    pub fn set_fixed(&self, rope_world: &mut RopeWorld, x: usize, y: usize) {
        let id = self.grid[y][x];
        rope_world.nodes[id].node_type = NodeType::Fixed;
    }

    pub fn get_quad(&self, rope_world: &RopeWorld, x: usize, y: usize) -> LatticeQuad {
        LatticeQuad {
            top_left: rope_world.get_node(self.grid[y-1][x-1]).pos,
            top_right: rope_world.get_node(self.grid[y-1][x]).pos,
            bot_left: rope_world.get_node(self.grid[y][x-1]).pos,
            bot_right: rope_world.get_node(self.grid[y][x]).pos,
        }
    }

    pub fn get_quad_handle_triangle(&self, rope_world: &RopeWorld, x: usize, y: usize) -> LatticeQuad {
        LatticeQuad {
            top_left: rope_world.get_node(self.grid[y-1][x-1]).pos,
            top_right: if (x < self.grid[y-1].len()) {
                rope_world.get_node(self.grid[y-1][x]).pos
            }
            else {
                rope_world.get_node(*self.grid[y-1].last().unwrap()).pos
            },
            bot_left: rope_world.get_node(self.grid[y][x-1]).pos,
            bot_right: rope_world.get_node(self.grid[y][x]).pos,
        }
    }

    pub fn draw_shadow(&self, rope_world: &RopeWorld, p_base: V2) {
        // Shadow
        let h = self.grid.len();
        let w = self.grid[h-1].len();

        for x in 1..w {
            let y = h - 1;

            let mut quad = self.get_quad_handle_triangle(rope_world, x, y);
            quad.offset(p_base);

            quad.draw_left(crate::BLACK);
            quad.draw_right(crate::BLACK);
        }
    }

    pub fn draw_curtain(&self, rope_world: &RopeWorld, on_left: bool) {
        let h = self.grid.len();
        let w = self.grid[0].len();

        for y in 1..h {
            for x in 1..w {
                let quad = self.get_quad(rope_world, x, y);

                //const curtain_lighter: raylib_sys::Color = crate::hex_color("e94476".as_bytes());
                const curtain_darker: raylib_sys::Color = crate::hex_color("be3d64".as_bytes());

                let col = if x % 2 == 0 {
                    curtain_darker
                }
                else {
                    crate::RED
                };

                if (on_left) {
                    quad.draw_left(col);
                }
                else {
                    quad.draw_right(col);
                }
            }
        }
    }

    pub fn draw_flag(&self, rope_world: &RopeWorld, base_pos: V2) {
        let h = self.grid.len();
        let w = self.grid[0].len();
        for y in 1..h {
            for x in 1..w {
                let mut quad = self.get_quad(rope_world, x, y);
                quad.offset(base_pos);

                let col_a = if (x + y) % 2 == 0 {
                    crate::WHITE
                }
                else {
                    crate::GREEN
                };

                let col_b = if (x + y) % 2 == 0 {
                    crate::WHITE
                }
                else {
                    crate::RED
                };

                quad.draw_left(col_b);
                quad.draw_right(col_a);
            }
        }
    }

    pub fn draw_sail(&self, rope_world: &RopeWorld, base_pos: V2) {
        let h = self.grid.len();
        for y in 1..h {
            let w = self.grid[y].len();
            for x in 1..w {
                let mut quad = self.get_quad_handle_triangle(rope_world, x, y);
                quad.offset(base_pos);

                quad.draw_left(crate::WHITE);
                quad.draw_right(crate::WHITE);
            }
        }
    }
}

pub struct LatticeQuad {
    pub top_left: V2,
    pub top_right: V2,
    pub bot_left: V2,
    pub bot_right: V2,
}

impl LatticeQuad {
    pub fn offset(&mut self, offset: V2) {
        self.top_left += offset;
        self.top_right += offset;
        self.bot_left += offset;
        self.bot_right += offset;
    }

    pub fn draw_left(&self, col: raylib_sys::Color) {
        unsafe {
            raylib_sys::DrawTriangle(
                to_vector2(self.top_left),
                to_vector2(self.bot_left),
                to_vector2(self.top_right),
                col);
            raylib_sys::DrawTriangle(
                to_vector2(self.bot_right),
                to_vector2(self.top_right),
                to_vector2(self.bot_left),
                col);
        }
    }

    pub fn draw_right(&self, col: raylib_sys::Color) {
        unsafe {
            raylib_sys::DrawTriangle(
                to_vector2(self.top_left),
                to_vector2(self.top_right),
                to_vector2(self.bot_left),
                col);
            raylib_sys::DrawTriangle(
                to_vector2(self.bot_right),
                to_vector2(self.bot_left),
                to_vector2(self.top_right),
                col);
        }
    }
}