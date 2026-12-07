// The antenna bots wear: a short GrassStalk (grass.rs, Crunda's grass) rooted on the head, stood back up every tick and
// left to wobble as the player hops, slides and gets pushed. Where it's rooted is one offset per skin (AntennaConfig),
// in the sprite's pixels: the hop animation moves the head a pixel or two, too fast to see the root not following.
// Visual only: ticked in tick_visuals, drawn just after the player's sprite (so reflections and clipping get it too).

use std::mem::MaybeUninit;

use crossy_multi_core::math::V2;
use fields_iter::FieldsInspect;

use crate::config_types::ConfigColor;
use crate::grass::GrassStalk;
use crate::player_local::PlayerSkin;
use crate::rope::RopeWorld;

#[derive(Debug, Default, FieldsInspect)]
pub struct AntennaConfig {
    // The stalk: segments of segment_len pixels, straight up.
    pub segments: i32,
    pub segment_len: f32,
    // Standing it back up each tick (GrassStalk::stand: the push on the first segment, and the fraction of it on
    // each further one), and the velocity each node keeps a tick on top of RopeConfig's friction.
    pub stand: f32,
    pub stand_falloff: f32,
    pub damp: f32,
    // Root to tip, and the one pixel bobble on the end.
    pub stalk_color: ConfigColor,
    pub tip_color: ConfigColor,
    pub bobble_color: ConfigColor,
    // Per skin, the sprite pixel (from its top left, unflipped) the antenna grows from.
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

// Where the antenna grows from for a player of this skin whose sprite (width pixels wide) is drawn with its top left
// at sprite_pos, flipped or not: the middle of the offset pixel's column, at its top.
pub fn root_for(skin: PlayerSkin, sprite_pos: V2, width: f32, x_flip: bool) -> V2 {
    let offset = skin_offset(antenna_config(), skin);
    let x = if x_flip { width - 1.0 - offset.x } else { offset.x };
    sprite_pos + V2::new(x + 0.5, offset.y)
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
    // Standing straight up from root.
    pub fn new(root: V2) -> Self {
        let cfg = antenna_config();
        let segments = cfg.segments.max(1);
        let mut rope_world = RopeWorld::default();
        let stalk = GrassStalk::create(&mut rope_world, root, V2::new(0.0, -1.0), segments as usize, cfg.segment_len);
        Self {
            rope_world,
            stalk,
            root,
            segments,
            segment_len: cfg.segment_len,
        }
    }

    // A tick with the head at root: the root moves there and the rest follows, standing back up.
    pub fn tick(&mut self, root: V2) {
        let cfg = antenna_config();

        // A jump (a new round, joining) rather than a move, or a new shape: start again, standing up.
        const JUMP_PX: f32 = 8.0;
        if root.dist(self.root) > JUMP_PX || self.segments != cfg.segments.max(1) || self.segment_len != cfg.segment_len {
            *self = Self::new(root);
            return;
        }

        self.root = root;
        self.rope_world.nodes[self.stalk.root_node].pos = root;
        self.stalk.stand(&mut self.rope_world, V2::new(0.0, -1.0), cfg.stand, cfg.stand_falloff);
        for &id in self.stalk.child_ids.iter() {
            self.rope_world.nodes[id].damp(cfg.damp);
        }
        self.rope_world.tick(1.0);
    }

    pub fn draw(&self) {
        let cfg = antenna_config();
        self.stalk.draw(&self.rope_world, *cfg.stalk_color, *cfg.tip_color);
        if let Some(&tip) = self.stalk.child_ids.last() {
            let p = self.rope_world.nodes[tip].pos;
            unsafe { raylib_sys::DrawPixel(p.x.floor() as i32, p.y.floor() as i32, *cfg.bobble_color) };
        }
    }
}
