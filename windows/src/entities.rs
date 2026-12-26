use crate::config_types::ConfigColor;
use raylib_sys::Color;
use strum::IntoEnumIterator;
use strum_macros::EnumIter;

use crossy_multi_core::{crossy_ruleset::{CrossyRulesetFST, RulesState}, map::{Map, RowType}, math::V2, CoordPos, PlayerId, Pos};
use froggy_rand::{FroggyGenArgs, FroggyRand};

use fields_iter::FieldsInspect;
use std::mem::MaybeUninit;

// Small visual-only entities: dust, bubbles, snow, crowns, spectators.
#[derive(Debug, Default, FieldsInspect)]
pub struct ParticlesConfig {
    // Dust puffs start at a random scale and lose dust_shrink scale per tick.
    pub dust_scale: FroggyGenArgs,
    pub dust_shrink: f32,

    // Dust kicked up when a player starts a hop, hop_dust_offset pixels from them.
    pub hop_dust_count: i32,
    pub hop_dust_offset: FroggyGenArgs,

    // Chance per tick an outfit switcher puffs dust, and how far from it.
    pub outfit_switcher_dust_chance: f32,
    pub outfit_switcher_dust_offset: FroggyGenArgs,

    // Bubbles left by a drowning player.
    pub drown_bubble_count: i32,
    pub drown_bubble_offset: FroggyGenArgs,
    pub drown_bubble_scale: FroggyGenArgs,
    // Scale lost and pixels risen per tick.
    pub bubble_shrink: f32,
    pub bubble_rise: f32,

    // Chance per tick per visible icy row of a new snowflake.
    pub snowflake_spawn_chance: f32,
    pub snowflake_fall: f32,
    pub snowflake_sway: f32,
    pub snowflake_sway_freq: f32,
    // Radius grows by snowflake_grow per tick up to snowflake_max_radius.
    pub snowflake_grow: f32,
    pub snowflake_max_radius: f32,
    pub snowflake_lifetime: i32,

    // Fire biome ambient particles: chance per tick per visible fire cell of a new ember/soot mote.
    pub fire_ember_spawn_chance: f32,
    pub fire_soot_spawn_chance: f32,
    pub fire_ember_rise: f32,
    pub fire_soot_fall: f32,
    pub fire_mote_drift: f32,
    pub fire_mote_sway: f32,
    pub fire_mote_sway_freq: f32,
    pub fire_ember_lifetime: i32,
    pub fire_soot_lifetime: i32,
    // Smoke puffs drifting up from fire cells.
    pub fire_smoke_spawn_chance: f32,
    pub fire_smoke_rise: f32,
    pub fire_smoke_lifetime: i32,
    // Extinguish burst when a block is pushed onto a flame.
    pub extinguish_smoke_count: i32,
    pub extinguish_ember_count: i32,
    pub extinguish_soot_count: i32,
    pub extinguish_offset: FroggyGenArgs,
    pub extinguish_drift: f32,
    pub extinguish_smoke_lifetime: i32,
    pub extinguish_ember_lifetime: i32,
    pub extinguish_soot_lifetime: i32,

    // A winner's crowns appear one at a time, crown_stagger_frames apart, and last crown_lifetime frames.
    pub crown_stagger_frames: i32,
    pub crown_lifetime: i32,
}

pub static mut g_particles_config: MaybeUninit<ParticlesConfig> = MaybeUninit::uninit();

pub fn particles_config() -> &'static ParticlesConfig {
    unsafe { g_particles_config.assume_init_ref() }
}

// Scenery: foliage on path rows, spectators around the start, outfit switchers in the lobby.
#[derive(Debug, Default, FieldsInspect)]
pub struct PropsConfig {
    // Chance per tile of a foliage prop on path and lobby rows.
    pub foliage_chance: f32,
    // Fire biome: chance per NoBlock bed tile of a vegetable prop, and per Wall tile of a runner-bean frame.
    pub fire_biome_veg_chance: f32,
    pub fire_biome_bean_chance: f32,
    // The flies arena: chance per tile of a foliage prop in its room, and on the grass round its walls.
    pub arena_foliage_chance: f32,
    pub arena_border_foliage_chance: f32,
    // The flies arena's crowds standing above and below its stands: the chance of a spectator in each spot.
    pub arena_crowd_chance: f32,

    // The flies arena's bunting across the bottom, over its river's bank (the river reflects it): two strings, each from
    // the screen's edge to bunting_inner_x pixels from its middle, hung at bunting_y and sagging bunting_sag pixels in the middle. Flags
    // every bunting_spacing pixels, bunting_flag_w wide and bunting_flag_h long, swinging bunting_sway_px at
    // bunting_sway_speed radians a tick (each a little behind the one before), in the bunting colours in turn.
    pub bunting_y: f32,
    pub bunting_inner_x: f32,
    pub bunting_sag: f32,
    pub bunting_spacing: f32,
    pub bunting_flag_w: f32,
    pub bunting_flag_h: f32,
    pub bunting_sway_px: f32,
    pub bunting_sway_speed: f32,
    pub bunting_string: ConfigColor,
    pub bunting_0: ConfigColor,
    pub bunting_1: ConfigColor,
    pub bunting_2: ConfigColor,
    pub bunting_3: ConfigColor,

    // Chance of a spectator in each spot: on the stands, in front of them, below them.
    pub spectator_stands_chance: f32,
    pub spectator_front_chance: f32,
    pub spectator_below_chance: f32,
    // Chance per tick a spectator starts a jump, and how long the jump lasts.
    pub spectator_jump_chance: f32,
    pub spectator_jump_frames: i32,

    // Chance per tick in the lobby of a new outfit switcher (up to 4, once anyone has joined).
}

pub static mut g_props_config: MaybeUninit<PropsConfig> = MaybeUninit::uninit();

pub fn props_config() -> &'static PropsConfig {
    unsafe { g_props_config.assume_init_ref() }
}

use crate::{player_local::{PlayerLocal, Skin}, raft::RaftSail, sprites};
use crossy_multi_core::skin::PlayerSkin;

// What a scene's props are: a round (stands, crowd and foliage along the way), the lobby/end screens (foliage, and
// the winner/all-left screens are on the lobby too), or the flies arena (stands and crowd).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PropScene {
    Lobby,
    Round,
    Arena,
}

impl PropScene {
    pub fn of(rules_state: &RulesState) -> Self {
        match &rules_state.fst {
            CrossyRulesetFST::RoundWarmup(_) | CrossyRulesetFST::Round(_) | CrossyRulesetFST::RoundCooldown(_) => PropScene::Round,
            CrossyRulesetFST::Lobby { .. } | CrossyRulesetFST::EndWinner(_) | CrossyRulesetFST::EndAllLeft(_) => PropScene::Lobby,
            CrossyRulesetFST::FliesWarmup(_) | CrossyRulesetFST::Flies(_) | CrossyRulesetFST::FliesEnd(_) => PropScene::Arena,
        }
    }
}

pub struct PropController {
    // Foliage is made for rows down from here (rows come on screen from the top).
    gen_to : i32,
    // Props are made once, on the first tick of this scene.
    made: bool,
    pub t: i32,
}

impl PropController {
    pub fn new() -> Self {
        Self {
            gen_to: 20,
            made: false,
            t: 0,
        }
    }

    pub fn create_stands(entities: &mut EntityManager) -> (CoordPos, CoordPos) {
        let stand_left_id = entities.create_entity(Entity {
            id: 0,
            entity_type: EntityType::Prop,
            pos: Pos::new_coord(0, 10)
        });
        let stand_left_pos = {
            let stand_left = entities.props.get_mut(stand_left_id).unwrap();
            stand_left.depth = Some(100);
            stand_left.sprite = "stand";
            stand_left.draw_offset = V2::new(4.0, 0.0);
            stand_left.pos
        };

        let stand_right_id = entities.create_entity(Entity {
            id: 0,
            entity_type: EntityType::Prop,
            pos: Pos::new_coord(15, 10)
        });

        let stand_right_pos = {
            let stand_right = entities.props.get_mut(stand_right_id).unwrap();
            stand_right.depth = Some(100);
            stand_right.sprite = "stand";
            stand_right.flipped = true;
            stand_right.draw_offset = V2::new(-4.0, 0.0);
            stand_right.pos
        };

        (stand_left_pos, stand_right_pos)
    }

    // rules_state: the committed frame's. A SceneWorld is made per SceneKey, so the props are made on its first
    // tick and then follow the scene's rules state (round -> cooldown, lobby <-> end screens).
    pub fn tick(&mut self, rules_state: &RulesState, map: &Map, entities: &mut EntityManager, screen_y: i32) {
        self.t += 1;

        let round_id = rules_state.fst.get_round_id() as i32;
        let game_id = rules_state.game_id as i32;

        let rand = FroggyRand::from_hash((map.get_seed(), (round_id, game_id)));

        if !self.made {
            self.made = true;
            self.gen_to = 20;
            match PropScene::of(rules_state) {
                PropScene::Round => Self::create_crowd(rand, entities),
                PropScene::Arena => Self::create_arena_crowd(rand, map, entities),
                PropScene::Lobby => {}
            }
        }

        self.generate_foliage(rand, rules_state, map, entities);

        let rows = map.get_row_view(rules_state.fst.get_round_id(), screen_y);
        for row in &rows {
            if let RowType::IcyRow(_icy_state) = &row.row.row_type {
                if rand.gen_unit((self.t, row.y, "snow")) < particles_config().snowflake_spawn_chance {
                    let x = rand.gen_unit((self.t, row.y, "x")) * 160.0;
                    entities.snowflakes.create(Pos::Absolute(V2::new(x, row.y as f32 * 8.0 - 32.0)));
                }
            }
            if let RowType::BlockStage(descr) = &row.row.row_type {
                use crossy_multi_core::map::block_stage::BlockStageCell;
                for x in 0..20 {
                    if descr.cells.cell(x) != BlockStageCell::Lava {
                        continue;
                    }
                    Self::spawn_fire_motes(rand, self.t, row.y, x, entities);
                }
            }
        }
    }

    // Announcing the fire biome: embers rise and soot drifts off each visible fire cell, keyed off tick/row/x so
    // captures repeat frame for frame.
    fn spawn_fire_motes(rand: FroggyRand, t: i32, row_y: i32, x: i32, entities: &mut EntityManager) {
        let cfg = particles_config();
        let cell_rand = rand.subrand((t, row_y, x));

        if cell_rand.gen_unit("fire_ember") < cfg.fire_ember_spawn_chance {
            let px = x as f32 * 8.0 + cell_rand.gen_unit("ember_x") * 8.0;
            let py = row_y as f32 * 8.0 + 2.0 + cell_rand.gen_unit("ember_y") * 5.0;
            let mote = entities.fire_motes.create(Pos::Absolute(V2::new(px, py)));
            mote.kind = FireMoteKind::Ember;
            mote.t_max = cfg.fire_ember_lifetime;
            mote.drift = (cell_rand.gen_unit("ember_drift") - 0.5) * cfg.fire_mote_drift;
            mote.seed = cell_rand.gen_unit("ember_seed") * std::f32::consts::TAU;
        }

        if cell_rand.gen_unit("fire_soot") < cfg.fire_soot_spawn_chance {
            let px = x as f32 * 8.0 + cell_rand.gen_unit("soot_x") * 8.0;
            let py = row_y as f32 * 8.0 + cell_rand.gen_unit("soot_y") * 8.0;
            let mote = entities.fire_motes.create(Pos::Absolute(V2::new(px, py)));
            mote.kind = FireMoteKind::Soot;
            mote.t_max = cfg.fire_soot_lifetime;
            mote.drift = (cell_rand.gen_unit("soot_drift") - 0.5) * cfg.fire_mote_drift;
            mote.seed = cell_rand.gen_unit("soot_seed") * std::f32::consts::TAU;
        }

        if cell_rand.gen_unit("fire_smoke") < cfg.fire_smoke_spawn_chance {
            let px = x as f32 * 8.0 + cell_rand.gen_unit("smoke_x") * 8.0;
            let py = row_y as f32 * 8.0 + cell_rand.gen_unit("smoke_y") * 6.0;
            let mote = entities.fire_motes.create(Pos::Absolute(V2::new(px, py)));
            mote.kind = FireMoteKind::Smoke;
            mote.t_max = cfg.fire_smoke_lifetime;
            mote.drift = (cell_rand.gen_unit("smoke_drift") - 0.5) * cfg.fire_mote_drift;
            mote.seed = cell_rand.gen_unit("smoke_seed") * std::f32::consts::TAU;
        }
    }

    // A round's stands, and spectators in them, in front of them and below them.
    fn create_crowd(rand: FroggyRand, entities: &mut EntityManager) {
        let (stand_left_pos, stand_right_pos) = Self::create_stands(entities);

        let props = props_config();
        let prob_stands = props.spectator_stands_chance;
        let ymin = stand_left_pos.y as f32 * 8.0 + 8.0;
        for ix in 0..4 {
            for iy in 0..4 {
                let x = stand_left_pos.x as f32 * 8.0 + ix as f32 * 8.0 + 4.0;
                let y = ymin + x / 2.0 + 4.0 + 8.0 * iy as f32;// + 2.0;
                Spectator::rand(rand, V2::new(x + 4.0, y), false, prob_stands, entities);
            }
        }

        for ix in 0..4 {
            for iy in 0..4 {
                let x = stand_right_pos.x as f32 * 8.0 + ix as f32 * 8.0 - 4.0;
                let y = ymin - 4.0 * ix as f32 + 16.0 + 8.0 * iy as f32;// + 2.0;
                Spectator::rand(rand, V2::new(x + 4.0, y), true, prob_stands, entities);
            }
        }

        let prob_front = props.spectator_front_chance;
        for iy in 0..7 {
            // In front of left stand
            let yy = 13.0 * 8.0 + iy as f32 * 8.0;
            let xx = stand_left_pos.x as f32 * 8.0 + 4.0 * 8.0 + 8.0;
            Spectator::rand(rand, V2::new(xx, yy), false, prob_front, entities);

            // In front of right stand
            let xx = 14.0 * 8.0;
            Spectator::rand(rand, V2::new(xx, yy), true, prob_front, entities);
        }

        let prob_below = props.spectator_below_chance;
        for ix in 0..5 {
            for iy in 0..2 {
                let yy = 18.0 * 8.0 + iy as f32 * 8.0;

                // Below left stand
                let xx = stand_left_pos.x as f32 + ix as f32 * 8.0 - 8.0 + 4.0;
                Spectator::rand(rand, V2::new(xx, yy), false, prob_below, entities);

                // Below right stand
                let xx = 15.0 * 8.0 + ix as f32 * 8.0;
                Spectator::rand(rand, V2::new(xx, yy), true, prob_below, entities);
            }
        }
    }

    // The flies arena's crowd, round its room (core's map/arena.rs): the race's stands down each side, a tile out from the room's walls (so
    // each hangs a tile off the screen), spectators on their steps where the race's sit on theirs
    // (spectator_stands_chance), and more standing above and below each stand (arena_crowd_chance). Not along the top
    // (the clock) or the bottom (the bunting and the river).
    fn create_arena_crowd(rand: FroggyRand, map: &Map, entities: &mut EntityManager) {
        // Each stand's top left, in tiles: 74 pixels tall, a tile down from the room's top.
        let room = map.arena_layout();
        let left = CoordPos::new(room.left - 6, room.top + 1);
        let right = CoordPos::new(room.right + 2, room.top + 1);
        for (pos, flipped) in [(left, false), (right, true)] {
            let id = entities.create_entity(Entity {
                id: 0,
                entity_type: EntityType::Prop,
                pos: Pos::Coord(pos),
            });
            let stand = entities.props.get_mut(id).unwrap();
            stand.depth = Some(100);
            stand.sprite = "stand";
            stand.flipped = flipped;
        }

        // On the steps: the left stand's rise to the left, the right's to the right (the race's offsets).
        let props = props_config();
        let left_px = V2::new(left.x as f32, left.y as f32) * 8.0;
        let right_px = V2::new(right.x as f32, right.y as f32) * 8.0;
        for ix in 0..4 {
            for iy in 0..4 {
                let x = 4.0 + 8.0 * ix as f32;
                let left_y = 14.0 + 4.0 * ix as f32 + 8.0 * iy as f32;
                Spectator::rand(rand, left_px + V2::new(x, left_y), false, props.spectator_stands_chance, entities);
                let right_y = 24.0 - 4.0 * ix as f32 + 8.0 * iy as f32;
                Spectator::rand(rand, right_px + V2::new(x, right_y), true, props.spectator_stands_chance, entities);
            }
        }

        // Standing above and below each stand: two rows each, on the border's on-screen tiles (between the screen's edge
        // and the room's wall), staggered, facing in.
        let stand_top = left_px.y;
        let stand_bottom = stand_top + sprites::get_sprite("stand")[0].height as f32;
        let wall_left = room.left as f32 * 8.0 - 8.0;
        let wall_right = (room.right + 2) as f32 * 8.0;
        for ix in 0..4 {
            let stagger = 3.0 * (ix % 2) as f32;
            let left_x = wall_left - 8.0 * (ix + 1) as f32;
            let right_x = wall_right + 8.0 * ix as f32;
            for iy in 0..2 {
                for y in [stand_top - 16.0 + 8.0 * iy as f32 - stagger, stand_bottom + 2.0 + 8.0 * iy as f32 + stagger] {
                    Spectator::rand(rand, V2::new(left_x, y), false, props.arena_crowd_chance, entities);
                    Spectator::rand(rand, V2::new(right_x, y), true, props.arena_crowd_chance, entities);
                }
            }
        }
    }

    // Foliage on the path rows (and the lobby's), for rows coming on screen: down to 32 rows above the rules' screen.
    fn generate_foliage(&mut self, rand: FroggyRand, rules_state: &RulesState, map: &Map, entities: &mut EntityManager) {
        let round_id = rules_state.fst.get_round_id();
        let gen_to_target = rules_state.fst.get_screen_y();
        //while (self.gen_to > gen_to_target - 4) {
        while (self.gen_to > gen_to_target - 32) {
            let row = map.get_row(round_id, self.gen_to);
            match &row.row_type {
                RowType::Path{wall_width} => {
                    for xu in *wall_width..(19-*wall_width) {
                        let x = xu as i32;
                        if rand.gen_unit((x, self.gen_to, "prop")) < props_config().foliage_chance {
                            let pos = Pos::new_coord(x as i32, self.gen_to);
                            //println!("Pos wallwidth {} {} {:?}", *wall_width, xu, pos);
                            let prop_id = entities.create_entity(Entity {
                                id: 0,
                                entity_type: EntityType::Prop,
                                pos,
                            });
                            let foliage = entities.props.get_mut(prop_id).unwrap();
                            foliage.sprite = "foliage";
                            let image_count = sprites::get_sprite("foliage").len();
                            foliage.image_index = (rand.gen_unit((x, self.gen_to, "ii")) * image_count as f32).floor() as i32;
                            foliage.dynamic_depth = Some(-100.0);
                        }
                    }
                },
                // The flies arena: in its room, and some on the grass round it (not on its walls).
                RowType::Arena { blocks } => {
                    for x in 0..20 {
                        let open = blocks & (1 << x) == 0;
                        let next_to_room = arena_next_to_room(map, x, self.gen_to);
                        let chance = if open {
                            props_config().arena_foliage_chance
                        }
                        else if !next_to_room {
                            props_config().arena_border_foliage_chance
                        }
                        else {
                            0.0
                        };
                        if rand.gen_unit((x, self.gen_to, "prop")) < chance {
                            let prop_id = entities.create_entity(Entity {
                                id: 0,
                                entity_type: EntityType::Prop,
                                pos: Pos::new_coord(x, self.gen_to),
                            });
                            let foliage = entities.props.get_mut(prop_id).unwrap();
                            foliage.sprite = "foliage";
                            let image_count = sprites::get_sprite("foliage").len();
                            foliage.image_index = (rand.gen_unit((x, self.gen_to, "ii")) * image_count as f32).floor() as i32;
                            foliage.dynamic_depth = Some(-100.0);
                        }
                    }
                },
                // Fire biome: vegetable crops on NoBlock beds, and runner-bean cane frames on wall tiles.
                RowType::BlockStage(descr) => {
                    use crossy_multi_core::map::block_stage::BlockStageCell;
                    let props = props_config();
                    for x in 0..20 {
                        match descr.cells.cell(x) {
                            BlockStageCell::NoBlock => {
                                if rand.gen_unit((x, self.gen_to, "fire_biome_veg")) < props.fire_biome_veg_chance {
                                    let prop_id = entities.create_entity(Entity {
                                        id: 0,
                                        entity_type: EntityType::Prop,
                                        pos: Pos::new_coord(x, self.gen_to),
                                    });
                                    let veg = entities.props.get_mut(prop_id).unwrap();
                                    veg.sprite = "fire_veg";
                                    veg.image_index = rand.gen_usize_range((x, self.gen_to, "fire_veg_ii"), 0, crate::fire_biome::FIRE_BIOME_VEG_FRAMES - 1) as i32;
                                    veg.flipped = rand.gen_unit((x, self.gen_to, "fire_veg_flip")) < 0.5;
                                    veg.dynamic_depth = Some(-100.0);
                                }
                            }
                            BlockStageCell::Wall => {
                                if rand.gen_unit((x, self.gen_to, "fire_biome_bean")) < props.fire_biome_bean_chance {
                                    let prop_id = entities.create_entity(Entity {
                                        id: 0,
                                        entity_type: EntityType::Prop,
                                        pos: Pos::new_coord(x, self.gen_to),
                                    });
                                    let beans = entities.props.get_mut(prop_id).unwrap();
                                    beans.sprite = "fire_beans";
                                    beans.image_index = rand.gen_usize_range((x, self.gen_to, "fire_bean_ii"), 0, crate::fire_biome::FIRE_BIOME_BEAN_FRAMES - 1) as i32;
                                    beans.flipped = rand.gen_unit((x, self.gen_to, "fire_bean_flip")) < 0.5;
                                    beans.dynamic_depth = Some(-1.0);
                                }
                            }
                            _ => {}
                        }
                    }
                },
                //RowType::LobbyMain | RowType::Lobby => {
                RowType::LobbyMain => {
                    if row.row_id.to_y() > 0 {
                        // @Dedup with above
                        // Copypaste
                        for xu in 1..18 {
                            let x = xu as i32;
                            if rand.gen_unit((x, self.gen_to, "prop")) < props_config().foliage_chance {
                                let pos = Pos::new_coord(x as i32, self.gen_to);
                                //println!("Pos wallwidth {} {} {:?}", *wall_width, xu, pos);
                                let prop_id = entities.create_entity(Entity {
                                    id: 0,
                                    entity_type: EntityType::Prop,
                                    pos,
                                });
                                let foliage = entities.props.get_mut(prop_id).unwrap();
                                foliage.sprite = "foliage";
                                let image_count = sprites::get_sprite("foliage").len();
                                foliage.image_index = (rand.gen_unit((x, self.gen_to, "ii")) * image_count as f32).floor() as i32;
                                foliage.dynamic_depth = Some(-100.0);
                            }
                        }
                    }
                },
                _ => {},
            }

            self.gen_to -= 1;
        }
    }
}

// Whether a blocked tile of the flies arena is next to its room (sideways or diagonally): its walls, drawn as trees.
pub fn arena_next_to_room(map: &Map, x: i32, y: i32) -> bool {
    for dy in -1..=1 {
        for dx in -1..=1 {
            if !map.arena_blocked(CoordPos::new(x + dx, y + dy)) {
                return true;
            }
        }
    }
    false
}

#[repr(u8)]
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, EnumIter)]
pub enum EntityType {
    #[default]
    Unknown,
    Prop,
    Spectator,
    Car,
    Lillipad,
    Player,
    Corpse,
    Bubble,
    Dust,
    Crown,
    Snowflake,
    FireMote,
    OutfitSwitcher,
    RaftSail,
}

#[derive(Debug, Clone, Copy)]
pub struct Entity {
    pub entity_type: EntityType,
    pub pos: Pos,
    pub id: i32,
}

impl Entity {
    pub fn get_r(&self) -> f32 {
        8.0
    }
}

pub trait IsEntity {
    fn create(e: Entity) -> Self;
    fn get(&self) -> Entity;
    fn set_pos(&mut self, p: Pos);
    fn get_depth(&self) -> i32;

    // Visual-only animation, once per tick (not while paused).
    fn tick_visuals(&mut self) {
    }

    // Must not change state, so a frame can be drawn more than once.
    fn draw(&self);

    fn alive(&self, _camera_y_max: f32) -> bool {
        true
    }
}

pub struct EntityContainer<T : IsEntity> {
    pub entity_type: EntityType,
    pub inner: Vec<T>,
}

impl<T: IsEntity> EntityContainer<T> {
    pub fn new(entity_type: EntityType) -> Self {
        Self {
            entity_type,
            inner: Default::default(),
        }
    }

    pub fn update_from_entity(&mut self, e : Entity) {
        assert!(self.entity_type == e.entity_type);
        if let Some(x) = self.get_mut(e.id) {
            x.set_pos(e.pos);
        }
    }

    pub fn create_entity(&mut self, mut e: Entity) -> i32 {
        assert!(self.entity_type == e.entity_type);
        unsafe {
            e.id = g_next_id;
            g_next_id += 1;
        }
        self.inner.push(T::create(e));
        e.id
    }

    pub fn create(&mut self, pos: Pos) -> &mut T {
        self.create_entity(Entity {
            id: 0,
            entity_type: self.entity_type,
            pos,
        });

        // Assumes we push to the end of the inner vector
        self.inner.last_mut().unwrap()
    }

    pub fn get(&self, id: i32) -> Option<&T> {
        self.inner.iter().find(|x| x.get().id == id)
    }

    pub fn draw(&self, e: Entity) {
        if let Some(entity) = self.get(e.id) {
            entity.draw();
        }
    }

    pub fn tick_visuals(&mut self) {
        for x in self.inner.iter_mut() {
            x.tick_visuals();
        }
    }

    pub fn get_mut(&mut self, id: i32) -> Option<&mut T> {
        self.inner.iter_mut().find(|x| x.get().id == id)
    }

    pub fn delete_entity_id(&mut self, id: i32) -> bool {
        let mut found_index: Option<usize> = None;
        for (i, x) in self.inner.iter().enumerate() {
            if x.get().id == id {
                found_index = Some(i);
            }
        }
        if let Some(i) = found_index {
            _ =self.inner.remove(i);
            true
        }
        else {
            false
        }
    }

    pub fn delete_entity(&mut self, e: Entity) -> bool {
        self.delete_entity_id(e.id)
    }

    pub fn prune_dead(&mut self, camera_y_max: f32) {
        let mut new = Vec::with_capacity(self.inner.len());

        let existing = std::mem::take(&mut self.inner);
        for e in existing {
            if e.alive(camera_y_max) {
                new.push(e);
            }
        }

        self.inner = new
    }

    pub fn extend_all_entities_depth(&self, all_entities: &mut Vec<(Entity, i32)>) {
        for x in &self.inner {
            let e = x.get();
            all_entities.push((e, x.get_depth()));
        }
    }
}

impl<'a, T: IsEntity> IntoIterator for &'a EntityContainer<T> {
    type IntoIter = std::slice::Iter<'a, T>;
    type Item = &'a T;

    fn into_iter(self) -> Self::IntoIter {
        self.inner.iter()
    }
}

// This may come back to bite me.
static mut g_next_id : i32 = 1;

pub struct EntityManager {
    pub props: EntityContainer<Prop>,
    pub spectators: EntityContainer<Spectator>,
    pub cars: EntityContainer<Car>,
    pub lillipads: EntityContainer<Lillipad>,
    pub players: EntityContainer<PlayerLocal>,
    pub bubbles: EntityContainer<Bubble>,
    pub corpses: EntityContainer<Corpse>,
    pub dust: EntityContainer<Dust>,
    pub crowns: EntityContainer<Crown>,
    pub snowflakes: EntityContainer<Snowflake>,
    pub fire_motes: EntityContainer<FireMote>,
    pub outfit_switchers: EntityContainer<OutfitSwitcher>,
    pub raft_sails: EntityContainer<RaftSail>,
}

macro_rules! map_over_entity {
    ($self:expr, $e:expr, $entity_type:expr, $f:ident) => {
        match $entity_type {
            EntityType::Prop => $self.props.$f($e),
            EntityType::Spectator => $self.spectators.$f($e),
            EntityType::Car => $self.cars.$f($e),
            EntityType::Lillipad => $self.lillipads.$f($e),
            EntityType::Player => $self.players.$f($e),
            EntityType::Bubble => $self.bubbles.$f($e),
            EntityType::Corpse => $self.corpses.$f($e),
            EntityType::Dust => $self.dust.$f($e),
            EntityType::Crown => $self.crowns.$f($e),
            EntityType::Snowflake => $self.snowflakes.$f($e),
            EntityType::FireMote => $self.fire_motes.$f($e),
            EntityType::OutfitSwitcher => $self.outfit_switchers.$f($e),
            EntityType::RaftSail => $self.raft_sails.$f($e),
            EntityType::Unknown => {
                panic!()
            }
        }
    };
}

impl EntityManager {
    pub fn new() -> Self {
        Self {
            props: EntityContainer::<Prop>::new(EntityType::Prop),
            spectators: EntityContainer::<Spectator>::new(EntityType::Spectator),
            cars: EntityContainer::<Car>::new(EntityType::Car),
            lillipads: EntityContainer::<Lillipad>::new(EntityType::Lillipad),
            players: EntityContainer::<PlayerLocal>::new(EntityType::Player),
            corpses: EntityContainer::<Corpse>::new(EntityType::Corpse),
            bubbles: EntityContainer::<Bubble>::new(EntityType::Bubble),
            dust: EntityContainer::<Dust>::new(EntityType::Dust),
            crowns: EntityContainer::<Crown>::new(EntityType::Crown),
            snowflakes: EntityContainer::<Snowflake>::new(EntityType::Snowflake),
            fire_motes: EntityContainer::<FireMote>::new(EntityType::FireMote),
            outfit_switchers: EntityContainer::<OutfitSwitcher>::new(EntityType::OutfitSwitcher),
            raft_sails: EntityContainer::<RaftSail>::new(EntityType::RaftSail),
        }
    }

    pub fn update_entity(&mut self, e: Entity) {
        map_over_entity!(self, e, e.entity_type, update_from_entity);
    }

    pub fn create_entity(&mut self, e: Entity) -> i32 {
        map_over_entity!(self, e, e.entity_type, create_entity)
    }

    pub fn delete_entity(&mut self, e: Entity) -> bool {
        map_over_entity!(self, e, e.entity_type, delete_entity)
    }

    pub fn extend_all_depth(&self, all_entities: &mut Vec<(Entity, i32)>) {
        // Done like this to make sure we dont forget to add.
        for entity_type in EntityType::iter()
        {
            if entity_type == EntityType::Unknown {
                continue;
            }

            map_over_entity!(self, all_entities, entity_type, extend_all_entities_depth);
        }
    }

    pub fn draw_entity(&self, e: Entity) {
        map_over_entity!(self, e, e.entity_type, draw)
    }

    pub fn tick_visuals(&mut self) {
        self.props.tick_visuals();
        self.spectators.tick_visuals();
        self.cars.tick_visuals();
        self.lillipads.tick_visuals();
        self.players.tick_visuals();
        self.bubbles.tick_visuals();
        self.corpses.tick_visuals();
        self.dust.tick_visuals();
        self.crowns.tick_visuals();
        self.snowflakes.tick_visuals();
        self.fire_motes.tick_visuals();
        self.outfit_switchers.tick_visuals();
        self.raft_sails.tick_visuals();
    }
}

pub struct Prop {
    id : i32,
    sprite: &'static str,
    image_index: i32,
    pub pos: CoordPos,
    draw_offset: V2,
    flipped: bool,
    depth: Option<i32>,
    // Drawn this far from its row's depth; negative is ground decoration, under everything (and not reflected).
    pub dynamic_depth: Option<f32>,
}

impl Prop {
    pub fn new(id: i32, pos: CoordPos) -> Self {
        Self {
            id,
            sprite: "unknown",
            image_index: 0,
            pos,
            draw_offset: V2::default(),
            flipped: false,
            depth: None,
            dynamic_depth: None,
        }
    }
}

pub struct Spectator {
    id : i32,
    sprite: &'static str,
    pos_0 : V2,
    pos: V2,
    dynamic_depth: i32,
    image_index: i32,
    flipped: bool,

    t: i32,

    jump_t: i32,
    jump_t_max: i32,
}

impl Spectator {
    pub fn new(id: i32, pos: V2) -> Self {
        Self {
            id,
            sprite: "frog",
            pos_0: pos,
            pos,
            dynamic_depth: 100,
            image_index: 0,
            flipped: false,

            t: 0,

            jump_t: 0,
            jump_t_max: props_config().spectator_jump_frames,
        }
    }

    pub fn rand(rand: FroggyRand, pos: V2, flipped: bool, prob: f32, entities: &mut EntityManager) {
        if (rand.gen_unit((pos.x as i32, pos.y as i32, "create_spectotor")) < prob) {
            let id = entities.create_entity(Entity {
                id: 0,
                entity_type: EntityType::Spectator,
                pos: Pos::Absolute(pos),
            });
            let spectator = entities.spectators.get_mut(id).unwrap();
            spectator.flipped = flipped;

            const SPECTATOR_SPRITES: [&'static str;6] = [
                "frog",
                "duck",
                "mouse",
                "bird",
                "snake",
                //"snake_alt",
                "frog_3",
            ];

            let x : &'static str = *rand.choose((pos.x as i32, pos.y as i32, "s_sprite"), &SPECTATOR_SPRITES[..]);
            spectator.sprite = x;
        }
    }
}

pub struct Car {
    pub id : i32,
    pub pos: V2,
    pub flipped: bool,
}

impl Car {
    pub fn new(id: i32, pos: V2) -> Self {
        Self {
            id,
            pos,
            flipped: false,
        }
    }
}

pub struct Lillipad {
    pub id : i32,
    pub pos: V2,
    pub image_index: i32,
    pub flipped: bool,
}

impl Lillipad {
    pub fn new(id: i32, pos: V2) -> Self {
        Self {
            id,
            pos,
            image_index: 0,
            flipped: false,
        }
    }
}

pub struct Bubble {
    pub id : i32,
    pub pos: V2,
    pub image_index: i32,
    pub flipped: bool,
    pub scale: f32,
}

impl Bubble {
    pub fn new(id: i32, pos: V2) -> Self {
        Self {
            id,
            pos,
            image_index: 0,
            flipped: false,
            scale: 1.0,
        }
    }
}

pub struct Corpse {
    pub id : i32,
    pub pos: V2,
    pub image_index: i32,
    pub flipped: bool,
    pub skin: Skin,
}

impl Corpse {
    pub fn new(id: i32, pos: V2) -> Self {
        Self {
            id,
            pos,
            image_index: 0,
            flipped: false,
            skin: Skin::default(),
        }
    }
}

pub struct Dust {
    pub id : i32,
    pub pos: V2,
    pub image_index: i32,
    pub flipped: bool,
    pub scale: f32,
    pub tint: Color,
}

impl Dust {
    pub fn new(id: i32, pos: V2) -> Self {
        Self {
            id,
            pos,
            image_index: 0,
            flipped: false,
            scale: 1.0,
            tint: crate::WHITE,
        }
    }
}

// A dust puff `offset` pixels from pos in a random direction.
pub fn create_dust(rand: FroggyRand, dust: &mut EntityContainer<Dust>, offset: FroggyGenArgs, pos: V2, alt_skin_color: Color) -> &mut Dust {
    let dust_off = rand.gen_args("off", offset);
    let dust_dir = rand.gen_unit("dir") * std::f32::consts::TAU;
    let pos = pos + V2::norm_from_angle(dust_dir) * dust_off;
    let dust_part = dust.create(Pos::Absolute(pos));
    dust_part.image_index = rand.gen_usize_range("frame", 0, 3) as i32;
    dust_part.scale = rand.gen_args("scale", particles_config().dust_scale);
    //if rand.gen_unit("col") < 0.25 {
    //    dust_part.tint = alt_skin_color;
    //}
    //else if rand.gen_unit("cola") < 0.5 {
    //    dust_part.tint = crate::lerp_color_rgba(crate::WHITE, alt_skin_color, 0.5);
    //}

    //let col_lerp_t = rand.gen_froggy("aa", 0.0, 1.0, 2).powf(2.0);
    //let col = crate::lerp_color_rgba(crate::WHITE, alt_skin_color, col_lerp_t);
    //dust_part.tint = col;

    //dust_part.tint = alt_skin_color;
    dust_part.tint = crate::lerp_color_rgba(crate::WHITE, alt_skin_color, 0.5);

    dust_part
}

pub struct Crown {
    pub id : i32,
    pub pos: V2,
    pub image_index: i32,
    pub t: i32,
    pub t_visible: i32,
    pub t_max: i32,
    pub owner: PlayerId,
    pub offset_i : usize,
}

impl Crown {
    // The crown as light, into the bloom light target (bloom.rs).
    pub fn draw_glow(&self, opacity: f32) {
        if self.t >= self.t_visible {
            let tint = sprites::with_opacity(crate::WHITE, opacity);
            sprites::draw_scaled_tinted("crown", self.image_index as usize, self.pos.x, self.pos.y, 1.0, tint);
        }
    }

    pub fn new(id: i32, pos: V2) -> Self {
        Self {
            id,
            pos,
            image_index: 0,
            t: 0,
            t_visible: particles_config().crown_stagger_frames,
            t_max: particles_config().crown_lifetime,
            owner: PlayerId(0),
            offset_i: 0,
        }
    }
}

pub struct Snowflake {
    pub id : i32,
    pub pos: V2,
    pub t: i32,
}

impl Snowflake {
    pub fn new(id: i32, pos: V2) -> Self {
        Self {
            id,
            pos,
            t: 0,
        }
    }
}

// The extinguish burst when a block lands on a flame: a puff of pale smoke, a spray of sparks and a scatter of
// soot from the bridged tile.
pub fn create_extinguish(rand: FroggyRand, fire_motes: &mut EntityContainer<FireMote>, center: V2) {
    let cfg = particles_config();
    for i in 0..cfg.extinguish_smoke_count {
        let rand = rand.subrand(("ext_smoke", i));
        let off = rand.gen_args("off", cfg.extinguish_offset);
        let dir = rand.gen_unit("dir") * std::f32::consts::TAU;
        let motor = fire_motes.create(Pos::Absolute(center + V2::norm_from_angle(dir) * off));
        motor.kind = FireMoteKind::Smoke;
        motor.t_max = cfg.extinguish_smoke_lifetime;
        motor.drift = (rand.gen_unit("drift") - 0.5) * cfg.extinguish_drift;
        motor.seed = rand.gen_unit("seed") * std::f32::consts::TAU;
    }
    for i in 0..cfg.extinguish_ember_count {
        let rand = rand.subrand(("ext_ember", i));
        let off = rand.gen_args("off", cfg.extinguish_offset);
        let dir = rand.gen_unit("dir") * std::f32::consts::TAU;
        let motor = fire_motes.create(Pos::Absolute(center + V2::norm_from_angle(dir) * off));
        motor.kind = FireMoteKind::Ember;
        motor.t_max = cfg.extinguish_ember_lifetime;
        motor.drift = (rand.gen_unit("drift") - 0.5) * cfg.extinguish_drift;
        motor.seed = rand.gen_unit("seed") * std::f32::consts::TAU;
    }
    for i in 0..cfg.extinguish_soot_count {
        let rand = rand.subrand(("ext_soot", i));
        let off = rand.gen_args("off", cfg.extinguish_offset);
        let dir = rand.gen_unit("dir") * std::f32::consts::TAU;
        let motor = fire_motes.create(Pos::Absolute(center + V2::norm_from_angle(dir) * off));
        motor.kind = FireMoteKind::Soot;
        motor.t_max = cfg.extinguish_soot_lifetime;
        motor.drift = (rand.gen_unit("drift") - 0.5) * cfg.extinguish_drift;
        motor.seed = rand.gen_unit("seed") * std::f32::consts::TAU;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FireMoteKind {
    Ember,
    Soot,
    Smoke,
}

pub struct FireMote {
    pub id : i32,
    pub pos: V2,
    pub t: i32,
    pub t_max: i32,
    pub kind: FireMoteKind,
    pub drift: f32,
    pub seed: f32,
}

impl FireMote {
    pub fn new(id: i32, pos: V2) -> Self {
        Self {
            id,
            pos,
            t: 0,
            t_max: 1,
            kind: FireMoteKind::Ember,
            drift: 0.0,
            seed: 0.0,
        }
    }
}

pub struct OutfitSwitcher {
    pub id : i32,
    pub pos: CoordPos,
    pub t: i32,
    pub skin: PlayerSkin,
}

impl OutfitSwitcher {
    pub fn new(id: i32, pos: CoordPos) -> Self {
        Self {
            id,
            pos,
            t: 0,
            skin: PlayerSkin::Frog,
        }
    }
}

/////////////////////////////////////////////////////////////

// Ugh

impl IsEntity for Prop {
    fn create(e: Entity) -> Self {
        Self::new(e.id, e.pos.get_coord())
    }

    fn get(&self) -> Entity {
        Entity {
            id: self.id,
            entity_type: EntityType::Prop,
            pos: Pos::Coord(self.pos),
        }
    }

    fn set_pos(&mut self, pos : Pos) {
        if let Pos::Coord(p) = pos {
            self.pos = p;
        }
    }

    fn alive(&self, camera_y_max: f32) -> bool {
        // @Perf
        let h = if self.sprite == "fire_veg" {
            8
        }
        else if self.sprite == "fire_beans" {
            8
        }
        else {
            crate::sprites::get_sprite(self.sprite)[0].height as i32
        };
        self.pos.y as f32 * 8.0 < h as f32 + camera_y_max
    }

    fn get_depth(&self) -> i32 {
        if let Some(d) = self.depth {
            return d;
        }

        if let Some(dynamic_depth) = self.dynamic_depth {
            return (self.pos.y as f32 * 8.0) as i32 + dynamic_depth as i32;
        }

        0
    }

    fn draw(&self) {
        if self.sprite == "fire_veg" || self.sprite == "fire_beans" {
            unsafe {
                let cfg = crate::fire_biome::fire_biome_colors_config();
                let px = (self.pos.x as f32 * 8.0 + self.draw_offset.x) as i32;
                let py = (self.pos.y as f32 * 8.0 + self.draw_offset.y) as i32;
                if self.sprite == "fire_veg" {
                    crate::fire_biome::draw_veg_prop(px, py, self.image_index, self.flipped, cfg);
                }
                else {
                    crate::fire_biome::draw_runner_beans_prop(px, py, self.image_index, self.flipped, cfg);
                }
            }
            return;
        }
        crate::sprites::draw_with_flip(
            &self.sprite,
            self.image_index as usize,
            self.pos.x as f32 * 8.0 + self.draw_offset.x,
            self.pos.y as f32 * 8.0 + self.draw_offset.y,
            self.flipped);
    }
}

impl IsEntity for Spectator {
    fn create(e: Entity) -> Self {
        Self::new(e.id, e.pos.get_abs())
    }

    fn get(&self) -> Entity {
        Entity {
            id: self.id,
            entity_type: EntityType::Spectator,
            pos: Pos::Absolute(self.pos),
        }
    }

    fn set_pos(&mut self, pos : Pos) {
        if let Pos::Absolute(p) = pos {
            self.pos = p;
        }
    }

    fn get_depth(&self) -> i32 {
        return (self.dynamic_depth as f32 * self.pos.y as f32) as i32;
    }

    fn tick_visuals(&mut self) {
        self.t += 1;
        let rand = FroggyRand::from_hash((self.t, self.pos.x as i32, self.pos.y as i32));
        //if (self.jump_t <= 0 && rand.gen_unit("jump") < 0.016) {
        if (self.jump_t <= 0 && rand.gen_unit("jump") < props_config().spectator_jump_chance) {
            self.jump_t = self.jump_t_max;
        }

        if (self.jump_t > 0) {
            self.jump_t -= 1;
            //self.pos.y = self.pos_0.y - (self.jump_t as f32 / self.jump_t_max as f32).sin() * 4.0;
            self.pos.y = self.pos_0.y;// - (self.jump_t as f32 / self.jump_t_max as f32).sin() * 4.0;
            self.image_index = (5.0 * (self.jump_t as f32 / self.jump_t_max as f32)).floor() as i32;
        }
        else {
            self.pos = self.pos_0;
            self.image_index = 0;
        }
    }

    fn draw(&self) {
        crate::sprites::draw("shadow", 0, self.pos_0.x, self.pos_0.y);
        crate::sprites::draw_with_flip(self.sprite, self.image_index as usize, self.pos.x, self.pos.y - 2.0, self.flipped);
    }
}

const spr_car_width : i32 = 24;
const spr_car_height : i32 = 16;
const car_sprite_count : i32 = 4;

impl IsEntity for Car {
    fn create(e: Entity) -> Self {
        Self::new(e.id, e.pos.get_abs())
    }

    fn get(&self) -> Entity {
        Entity {
            id: self.id,
            entity_type: EntityType::Car,
            pos: Pos::Absolute(self.pos),
        }
    }

    fn set_pos(&mut self, pos : Pos) {
        if let Pos::Absolute(p) = pos {
            self.pos = p;
        }
    }

    fn get_depth(&self) -> i32 {
        return self.pos.y as i32 + spr_car_height / 2
    }

    fn draw(&self) {
        let xx = self.pos.x - spr_car_width as f32 * 0.5;
        let image_index = (((100.0 + self.pos.x) / 8.0).floor().abs()) as i32 % car_sprite_count;
        sprites::draw_with_flip("car_flipped", image_index as usize, xx, self.pos.y - spr_car_height as f32 * 0.5, self.flipped);

        /*
        unsafe {
            if self.flipped {
                raylib_sys::DrawCircle(self.pos.x as i32, self.pos.y as i32, 6.0, crate::PINK);
            }
            else {
                raylib_sys::DrawCircle(self.pos.x as i32, self.pos.y as i32, 6.0, crate::BEIGE);
            }
        }
        */
    }
}

impl IsEntity for Lillipad {
    fn create(e: Entity) -> Self {
        Self::new(e.id, e.pos.get_abs())
    }

    fn get(&self) -> Entity {
        Entity {
            id: self.id,
            entity_type: EntityType::Lillipad,
            pos: Pos::Absolute(self.pos),
        }
    }

    fn set_pos(&mut self, pos : Pos) {
        if let Pos::Absolute(p) = pos {
            self.pos = p;
        }
    }

    fn get_depth(&self) -> i32 {
        self.pos.y as i32 - 1000
    }

    fn draw(&self) {
        sprites::draw("log", 0, self.pos.x, self.pos.y);
    }
}

impl IsEntity for Corpse {
    fn create(e: Entity) -> Self {
        Self::new(e.id, e.pos.get_abs())
    }

    fn get(&self) -> Entity {
        Entity {
            id: self.id,
            entity_type: EntityType::Corpse,
            pos: Pos::Absolute(self.pos),
        }
    }

    fn set_pos(&mut self, pos : Pos) {
        if let Pos::Absolute(p) = pos {
            self.pos = p;
        }
    }

    fn get_depth(&self) -> i32 {
        self.pos.y as i32 - 10
    }

    fn draw(&self) {
        sprites::draw(self.skin.dead_sprite, self.image_index as usize, self.pos.x, self.pos.y);
    }
}

impl IsEntity for Bubble {
    fn create(e: Entity) -> Self {
        Self::new(e.id, e.pos.get_abs())
    }

    fn get(&self) -> Entity {
        Entity {
            id: self.id,
            entity_type: EntityType::Bubble,
            pos: Pos::Absolute(self.pos),
        }
    }

    fn set_pos(&mut self, pos : Pos) {
        if let Pos::Absolute(p) = pos {
            self.pos = p;
        }
    }

    fn get_depth(&self) -> i32 {
        self.pos.y as i32
    }

    fn tick_visuals(&mut self) {
        let cfg = particles_config();
        self.scale -= cfg.bubble_shrink;
        self.pos.y -= cfg.bubble_rise;
    }

    fn draw(&self) {
        if (self.scale > 0.0) {
            //println!("Drawing bubble, pos : {}", self.pos);
            let size = 8.0 * self.scale;
            let x = self.pos.x - 0.5 * size;
            let y = self.pos.y - 0.5 * size;
            sprites::draw_scaled("bubble", self.image_index as usize, x, y, self.scale);
        }
    }

    fn alive(&self, _camera_y_max: f32) -> bool {
        self.scale > 0.0
    }
}

impl IsEntity for Dust {
    fn create(e: Entity) -> Self {
        Self::new(e.id, e.pos.get_abs())
    }

    fn get(&self) -> Entity {
        Entity {
            id: self.id,
            entity_type: EntityType::Dust,
            pos: Pos::Absolute(self.pos),
        }
    }

    fn set_pos(&mut self, pos : Pos) {
        if let Pos::Absolute(p) = pos {
            self.pos = p;
        }
    }

    fn get_depth(&self) -> i32 {
        self.pos.y as i32 - 20
    }

    fn tick_visuals(&mut self) {
        self.scale -= particles_config().dust_shrink;
    }

    fn draw(&self) {
        if (self.scale > 0.0) {
            let size = 8.0 * self.scale;
            let x = self.pos.x - 0.5 * size;
            let y = self.pos.y + 2.0 - 0.5 * size;
            sprites::draw_scaled_tinted("dust", self.image_index as usize, x, y, self.scale * 1.0, self.tint);
            sprites::draw_scaled_tinted("dust", self.image_index as usize, x, y, self.scale * 0.90, crate::WHITE);
        }
    }

    fn alive(&self, _camera_y_max: f32) -> bool {
        self.scale > 0.0
    }
}

impl IsEntity for Crown {
    fn create(e: Entity) -> Self {
        Self::new(e.id, e.pos.get_abs())
    }

    fn get(&self) -> Entity {
        Entity {
            id: self.id,
            entity_type: EntityType::Crown,
            pos: Pos::Absolute(self.pos),
        }
    }

    fn set_pos(&mut self, pos : Pos) {
        if let Pos::Absolute(p) = pos {
            self.pos = p;
        }
    }

    fn get_depth(&self) -> i32 {
        self.pos.y as i32 + 20
    }

    fn tick_visuals(&mut self) {
        self.t += 1;
    }

    fn draw(&self) {
        if self.t >= self.t_visible {
            sprites::draw("crown", self.image_index as usize, self.pos.x, self.pos.y);
        }
    }

    fn alive(&self, _camera_y_max: f32) -> bool {
        self.t < self.t_max
    }
}

impl IsEntity for Snowflake {
    fn create(e: Entity) -> Self {
        Self::new(e.id, e.pos.get_abs())
    }

    fn get(&self) -> Entity {
        Entity {
            id: self.id,
            entity_type: EntityType::Snowflake,
            pos: Pos::Absolute(self.pos),
        }
    }

    fn set_pos(&mut self, pos : Pos) {
        if let Pos::Absolute(p) = pos {
            self.pos = p;
        }
    }

    fn get_depth(&self) -> i32 {
        self.pos.y as i32 + 20
    }

    fn tick_visuals(&mut self) {
        self.t += 1;
        let cfg = particles_config();
        self.pos.y += cfg.snowflake_fall;
        self.pos.x += ((self.t as f32) * cfg.snowflake_sway_freq).sin() * cfg.snowflake_sway;
    }

    fn draw(&self) {
        unsafe {
            let cfg = particles_config();
            let scale = (cfg.snowflake_grow * self.t as f32).min(cfg.snowflake_max_radius);
            raylib_sys::DrawCircleLinesV(crate::to_vector2(self.pos), scale, crate::WHITE);
        }
    }

    fn alive(&self, _camera_y_max: f32) -> bool {
        self.t < particles_config().snowflake_lifetime
    }
}

impl IsEntity for FireMote {
    fn create(e: Entity) -> Self {
        Self::new(e.id, e.pos.get_abs())
    }

    fn get(&self) -> Entity {
        Entity {
            id: self.id,
            entity_type: EntityType::FireMote,
            pos: Pos::Absolute(self.pos),
        }
    }

    fn set_pos(&mut self, pos : Pos) {
        if let Pos::Absolute(p) = pos {
            self.pos = p;
        }
    }

    fn get_depth(&self) -> i32 {
        self.pos.y as i32 + 20
    }

    fn tick_visuals(&mut self) {
        self.t += 1;
        let cfg = particles_config();
        match self.kind {
            FireMoteKind::Ember => self.pos.y -= cfg.fire_ember_rise,
            FireMoteKind::Soot => self.pos.y += cfg.fire_soot_fall,
            FireMoteKind::Smoke => self.pos.y -= cfg.fire_smoke_rise,
        }
        self.pos.x += self.drift + ((self.t as f32 * cfg.fire_mote_sway_freq + self.seed).sin()) * cfg.fire_mote_sway;
    }

    fn draw(&self) {
        unsafe {
            let t = self.t as f32 / self.t_max.max(1) as f32;
            let alpha = (1.0 - t).clamp(0.0, 1.0);
            match self.kind {
                FireMoteKind::Ember => {
                    let col = if self.seed > std::f32::consts::PI { crate::YELLOW } else { crate::ORANGE };
                    raylib_sys::DrawRectangle(self.pos.x.round() as i32, self.pos.y.round() as i32, 2, 2, crate::sprites::with_opacity(col, alpha));
                }
                FireMoteKind::Soot => {
                    let col = if self.seed > std::f32::consts::PI { crate::DARKGREY } else { crate::BLACK };
                    raylib_sys::DrawRectangle(self.pos.x.round() as i32, self.pos.y.round() as i32, 2, 1, crate::sprites::with_opacity(col, alpha * 0.75));
                }
                FireMoteKind::Smoke => {
                    let size = 2 + (t * 2.0).round() as i32;
                    let px = self.pos.x.round() as i32 - size / 2;
                    let py = self.pos.y.round() as i32 - size / 2;
                    let col = crate::lerp_color_rgba(crate::GREY, crate::WHITE, 0.35);
                    raylib_sys::DrawRectangle(px, py, size, size, crate::sprites::with_opacity(col, alpha * 0.30));
                }
            }
        }
    }

    fn alive(&self, _camera_y_max: f32) -> bool {
        self.t < self.t_max
    }
}

impl IsEntity for OutfitSwitcher {
    fn create(e: Entity) -> Self {
        Self::new(e.id, e.pos.get_coord())
    }

    fn get(&self) -> Entity {
        Entity {
            id: self.id,
            entity_type: EntityType::OutfitSwitcher,
            pos: Pos::Coord(self.pos),
        }
    }

    fn set_pos(&mut self, pos : Pos) {
        if let Pos::Coord(p) = pos {
            self.pos = p;
        }
    }

    fn get_depth(&self) -> i32 {
        self.pos.y as i32 * 8 - 10
    }

    fn tick_visuals(&mut self) {
        self.t += 1;
    }

    fn draw(&self) {
        {
            //let scale = 1.0 + 0.2 * (self.t as f32 / 100.0).sin();
            //let rand = FroggyRand::new(self.t as u64);
            //let rand = rand.subrand(self.pos);
            let t_offset = (FroggyRand::from_hash(self.pos).gen_unit(0) * 3.141 * 2.0) as f32;

            let scale = 1.0;
            let mut p = V2::new(self.pos.x as f32 * 8.0, self.pos.y as f32 * 8.0);
            p.y -= 2.0;
            //p = p + V2::norm_from_angle(rand.gen_unit(0) as f32 * 3.141 * 2.0) * 0.24;
            p = p + V2::norm_from_angle(self.t as f32 * 0.1 + t_offset) * 1.0;//0.24;
            let xx = p.x;
            let yy = p.y;

            let shadow_pos = p + V2::new(0.0, 3.0);
            sprites::draw("shadow", 0, shadow_pos.x, shadow_pos.y);

            let skin = Skin::from_enum(self.skin);
            unsafe {
                let r = 8.0 * scale;
                let rec = raylib_sys::Rectangle {
                    //x: xx + 4.0 - r * 0.5,
                    //y: yy + 4.0 - r * 0.5,
                    x: xx,
                    y: yy,
                    width: r,
                    height: r,
                };

                let mut rec_border = rec;
                rec_border.x -= 1.0;
                rec_border.y -= 1.0;
                rec_border.width += 2.0;
                rec_border.height += 2.0;
                //raylib_sys::DrawRectangleLinesEx(rec_border, 1.0, crate::BLACK);
                raylib_sys::DrawRectangleRec(rec, crate::WHITE);
            }
            sprites::draw(&skin.sprite, 0, xx, yy);
        }
    }

    fn alive(&self, _camera_y_max: f32) -> bool {
        true
    }
}
