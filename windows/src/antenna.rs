// The antenna bots wear: a short bent stalk (a GrassStalk, grass.rs, Crunda's grass) rooted on the head, leaning back
// from the way the bot faces, with a light on the end: green while it's hopping, red while it stands still. Each tick
// it's pushed back into its bent shape and left to wobble as the player hops, slides and gets pushed. Where it's
// rooted is one offset per skin (AntennaConfig), in the sprite's pixels: the hop animation moves the head a pixel or
// two, too fast to see the root not following. Visual only: ticked in tick_visuals, drawn just before the player's
// sprite, behind it (and so in reflections and clipping too).

use std::mem::MaybeUninit;

use crossy_multi_core::math::V2;
use fields_iter::FieldsInspect;

use crate::config_types::ConfigColor;
use crate::grass::GrassStalk;
use crossy_multi_core::skin::PlayerSkin;
use crate::rope::RopeWorld;

#[derive(Debug, Default, FieldsInspect)]
pub struct AntennaConfig {
    // The stalk: segments of segment_len pixels. The first leans `lean` degrees back from straight up (away from the
    // way the bot faces), and each further one `bend` degrees more.
    pub segments: i32,
    pub segment_len: f32,
    pub lean: f32,
    pub bend: f32,
    // Pushing it back into shape each tick (as GrassStalk::stand: the push on the first segment, and the fraction of
    // it on each further one), and the velocity each node keeps a tick on top of RopeConfig's friction.
    pub stand: f32,
    pub stand_falloff: f32,
    pub damp: f32,
    // Root to tip, and the light on the end: while the bot hops, and while it stands still. The light glows (bloom.rs,
    // BloomConfig::antenna_glow_opacity) in a disc glow_radius pixels across.
    pub glow_radius: f32,
    pub stalk_color: ConfigColor,
    pub tip_color: ConfigColor,
    pub light_moving_color: ConfigColor,
    pub light_still_color: ConfigColor,
    // Per skin, the sprite pixel (from its top left, whichever way it faces) the antenna grows from.
    pub frog: V2,
    pub bird: V2,
    pub snake: V2,
    pub duck: V2,
    pub mouse: V2,
    pub wosh: V2,
    pub frog_alt: V2,
    pub frog_3: V2,
    pub sausage: V2,
}

pub static mut g_antenna_config: MaybeUninit<AntennaConfig> = MaybeUninit::uninit();

pub fn antenna_config() -> &'static AntennaConfig {
    unsafe { g_antenna_config.assume_init_ref() }
}

fn skin_offset(cfg: &AntennaConfig, skin: PlayerSkin) -> V2 {
    match skin {
        PlayerSkin::Frog => cfg.frog,
        PlayerSkin::Bird => cfg.bird,
        PlayerSkin::Snake => cfg.snake,
        PlayerSkin::Duck => cfg.duck,
        PlayerSkin::Mouse => cfg.mouse,
        PlayerSkin::Wosh => cfg.wosh,
        PlayerSkin::FrogAlt => cfg.frog_alt,
        PlayerSkin::Frog3 => cfg.frog_3,
        PlayerSkin::Sausage => cfg.sausage,
    }
}

// Where the antenna grows from for a player of this skin whose sprite is drawn with its top left at sprite_pos: the
// middle of the offset pixel's column, at its top. The same whichever way the sprite faces (it doesn't jump across
// the head when the player turns).
pub fn root_for(skin: PlayerSkin, sprite_pos: V2) -> V2 {
    let offset = skin_offset(antenna_config(), skin);
    sprite_pos + V2::new(offset.x + 0.5, offset.y)
}

// The way segment i points at rest: leaning back from straight up, more with each segment. A sprite faces right
// unflipped, so back is left; flipped (facing left), right.
fn rest_dir(cfg: &AntennaConfig, i: usize, x_flip: bool) -> V2 {
    let angle = (cfg.lean + cfg.bend * i as f32).to_radians();
    let back = if x_flip { 1.0 } else { -1.0 };
    V2::new(back * angle.sin(), -angle.cos())
}

pub struct Antenna {
    rope_world: RopeWorld,
    stalk: GrassStalk,
    root: V2,
    // What it was built with, to build it again when the config changes.
    segments: i32,
    segment_len: f32,
}

// RopeWorld isn't Debug; PlayerLocal, which holds an antenna, is.
impl std::fmt::Debug for Antenna {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Antenna {{ root: {:?} }}", self.root)
    }
}

impl Antenna {
    // At rest, bent back from root for a sprite flipped or not.
    pub fn new(root: V2, x_flip: bool) -> Self {
        let cfg = antenna_config();
        let segments = cfg.segments.max(1);

        let mut rope_world = RopeWorld::default();
        let root_node = rope_world.add_node_p(root);
        rope_world.nodes[root_node].node_type = crate::rope::NodeType::Fixed;
        let mut child_ids = Vec::with_capacity(segments as usize);
        let mut prev = root_node;
        let mut p = root;
        for i in 0..segments as usize {
            p += rest_dir(cfg, i, x_flip) * cfg.segment_len;
            let node = rope_world.add_node_p(p);
            rope_world.add_rope(prev, node);
            child_ids.push(node);
            prev = node;
        }

        Self {
            rope_world,
            stalk: GrassStalk {
                root_node,
                child_ids,
                rest_dir: rest_dir(cfg, 0, x_flip),
            },
            root,
            segments,
            segment_len: cfg.segment_len,
        }
    }

    // A tick with the head at root: the root moves there and the rest follows, pushed back into its bent shape.
    pub fn tick(&mut self, root: V2, x_flip: bool) {
        let cfg = antenna_config();

        // A jump (a new round, joining) rather than a move, or a new shape: start again, at rest.
        const JUMP_PX: f32 = 8.0;
        if root.dist(self.root) > JUMP_PX || self.segments != cfg.segments.max(1) || self.segment_len != cfg.segment_len {
            *self = Self::new(root, x_flip);
            return;
        }

        self.root = root;
        self.rope_world.nodes[self.stalk.root_node].pos = root;

        // GrassStalk::stand, with each segment pushed its own way so it bends.
        let mut push = cfg.stand;
        for (i, &id) in self.stalk.child_ids.iter().enumerate() {
            self.rope_world.nodes[id].pos += rest_dir(cfg, i, x_flip) * push;
            push *= cfg.stand_falloff;
            self.rope_world.nodes[id].damp(cfg.damp);
        }
        self.rope_world.tick(1.0);
    }

    fn tip(&self) -> V2 {
        match self.stalk.child_ids.last() {
            Some(&tip) => self.rope_world.nodes[tip].pos,
            None => self.root,
        }
    }

    fn light(moving: bool) -> raylib_sys::Color {
        let cfg = antenna_config();
        if moving { *cfg.light_moving_color } else { *cfg.light_still_color }
    }

    // The light on the end is green while the bot hops (`moving`) and red while it stands.
    pub fn draw(&self, moving: bool) {
        let cfg = antenna_config();
        self.stalk.draw(&self.rope_world, *cfg.stalk_color, *cfg.tip_color);
        let p = self.tip();
        unsafe { raylib_sys::DrawPixel(p.x.floor() as i32, p.y.floor() as i32, Self::light(moving)) };
    }

    // The light's glow, into the bloom light target (Client::draw_bloom_prepass): a disc round the light's pixel.
    pub fn draw_glow(&self, moving: bool, opacity: f32) {
        let cfg = antenna_config();
        let p = self.tip();
        let centre = raylib_sys::Vector2 { x: p.x.floor() + 0.5, y: p.y.floor() + 0.5 };
        let col = crate::sprites::with_opacity(Self::light(moving), opacity);
        unsafe { raylib_sys::DrawCircleV(centre, cfg.glow_radius * 0.5, col) };
    }
}
