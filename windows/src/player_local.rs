use crossy_multi_core::{bot::{Bot, BotSearch}, crossy_ruleset::{player_in_lobby_ready_zone, AliveState, CrossyRulesetFST}, game, map::RowType, math::V2, player::{PlayerStatePublic, MOVE_TICKS}, CoordPos, GameState, Input, PlayerId, PlayerInputs, Pos};
use crossy_rollback::Timeline;
use froggy_rand::FroggyRand;
use strum_macros::EnumString;

use crate::{audio, bigtext::BigTextController, client::VisualEffects, console, diff, entities::{create_dust, Bubble, Corpse, Crown, Dust, Entity, EntityContainer, EntityType, IsEntity, OutfitSwitcher}, gamepad_pressed, input::InputDevice, key_pressed, lerp_snap, sprites};

#[derive(Debug)]
pub struct PlayerLocal {
    pub entity_id: i32,
    pub player_id: PlayerId,
    pub pos: V2,
    pub moving: bool,
    pub x_flip: bool,
    pub image_index: i32,
    pub buffered_input: Input,
    pub created_corpse: bool,
    // The round created_corpse was set in, and the corpse made (hit by a car), so a death a rollback undoes can be
    // taken back (networked games: see tick).
    pub corpse_round: u8,
    pub corpse_entity: Option<i32>,
    // Networked games, other windows' players: a hop first seen late (its input arrived after it started) is drawn
    // from where the player was to the target over the ticks it has left, instead of jumping in partway. The hop
    // being drawn: its start, ticks, and (to tell a new one) the target and ticks left last seen.
    pub smooth_late_hops: bool,
    pub hop_from: V2,
    pub hop_ticks: f32,
    pub hop_seen_target: V2,
    pub hop_seen_remaining: u32,
    pub created_crowns: bool,
    pub t : i32,
    pub skin: Skin,
    pub visible: bool,
    pub controller_id: Option<i32>,
    pub steam_controller_id: Option<u64>,
    pub alive_state: AliveState,
    // Pixels lower than the grid while on the water (logs, the raft), which sits below the far bank's face. Set by
    // Client::tick from the water.
    pub water_drop: f32,
    // Bots wear one (antenna.rs).
    pub antenna: Option<crate::antenna::Antenna>,
}

const PLAYER_FRAME_COUNT: i32 = 5;

#[derive(Default)]
pub struct PlayerInputController {
    arrow_key_player: Option<PlayerId>,
    wasd_player: Option<PlayerId>,
    controller_a_players: [Option<PlayerId>;4],
    controller_b_players: [Option<PlayerId>;4],

    #[cfg(feature = "steam")]
    steam_input_players: crate::steam::SteamControllerMap<PlayerId>,

    // Players driven by bots (core's bot.rs) instead of a device, and the search they share (made with the first).
    bots: Vec<Bot>,
    bot_search: Option<Box<BotSearch>>,

    // A networked game (net_game.rs) has its players from the start: pressing a button on another device doesn't
    // join a new one.
    pub joins_disabled: bool,
}

impl PlayerInputController {
    // Joins a player driven by a bot. None if the game is full.
    pub fn add_bot(&mut self,
            timeline: &mut Timeline,
            players_local: &mut EntityContainer<PlayerLocal>,
            outfit_switchers: &EntityContainer<OutfitSwitcher>) -> Option<PlayerId>
    {
        let mut registration = None;
        let mut player_inputs = PlayerInputs::default();
        let mut new_players = Vec::new();
        let player_id = Self::create_player(&mut registration, Input::None, &mut player_inputs, timeline, players_local, outfit_switchers, &mut new_players, None, None)?;

        if self.bot_search.is_none() {
            self.bot_search = Some(Box::new(BotSearch::new()));
        }

        for player in players_local.inner.iter_mut() {
            if player.player_id == player_id {
                player.antenna = Some(crate::antenna::Antenna::new(player.antenna_root(), player.x_flip));
            }
        }
        self.bots.push(Bot::new(player_id, crate::bot_config::bot_config().to_params()));
        Some(player_id)
    }

    // Binds a device to a player that already exists (a networked game's own player).
    pub fn bind(&mut self, device: InputDevice, player_id: PlayerId) {
        match device {
            InputDevice::Arrows => self.arrow_key_player = Some(player_id),
            InputDevice::Wasd => self.wasd_player = Some(player_id),
            InputDevice::Pad(i) => self.controller_a_players[i as usize] = Some(player_id),
        }
    }

    // A bot drives a player that already exists (a networked game's own player).
    pub fn bind_bot(&mut self, player_id: PlayerId, players_local: &mut EntityContainer<PlayerLocal>) {
        if self.bot_search.is_none() {
            self.bot_search = Some(Box::new(BotSearch::new()));
        }
        for player in players_local.inner.iter_mut() {
            if player.player_id == player_id {
                player.antenna = Some(crate::antenna::Antenna::new(player.antenna_root(), player.x_flip));
            }
        }
        self.bots.push(Bot::new(player_id, crate::bot_config::bot_config().to_params()));
    }

    // Stops a bot driving a player (it's left to whatever device is bound to it).
    pub fn unbind_bot(&mut self, player_id: PlayerId, players_local: &mut EntityContainer<PlayerLocal>) {
        let mut i = 0;
        while i < self.bots.len() {
            if self.bots[i].player_id == player_id {
                self.bots.remove(i);
            }
            else {
                i += 1;
            }
        }
        for player in players_local.inner.iter_mut() {
            if player.player_id == player_id {
                player.antenna = None;
            }
        }
    }

    pub fn has_bot(&self, player_id: PlayerId) -> bool {
        for bot in self.bots.iter() {
            if bot.player_id == player_id {
                return true;
            }
        }
        false
    }

    // Unbinds a device from its player (so a bot can drive it alone).
    pub fn unbind(&mut self, device: InputDevice) {
        match device {
            InputDevice::Arrows => self.arrow_key_player = None,
            InputDevice::Wasd => self.wasd_player = None,
            InputDevice::Pad(i) => self.controller_a_players[i as usize] = None,
        }
    }

    pub fn bot_count(&self) -> usize {
        self.bots.len()
    }

    pub fn bots(&self) -> &[Bot] {
        &self.bots
    }

    pub fn remove(&mut self, remove_player_id: PlayerId) {
        for i in 0..self.bots.len() {
            if self.bots[i].player_id == remove_player_id {
                self.bots.remove(i);
                break;
            }
        }

        if let Some(pid) = self.arrow_key_player {
            if remove_player_id == pid {
                self.arrow_key_player = None;
            }
        }

        if let Some(pid) = self.wasd_player {
            if remove_player_id == pid {
                self.wasd_player = None;
            }
        }

        for i in 0..4 {
            if let Some(pid) = self.controller_a_players[i] {
                if remove_player_id == pid {
                    self.controller_a_players[i] = None;
                }
            }

            if let Some(pid) = self.controller_b_players[i] {
                if remove_player_id == pid {
                    self.controller_b_players[i] = None;
                }
            }
        }

        #[cfg(feature = "steam")]
        if let Some(i) = self.steam_input_players.find_value(remove_player_id) {
            self.steam_input_players.remove(i);
        }
    }

    // The player bound to this device, if any.
    pub fn player_for_device(&self, device: InputDevice) -> Option<PlayerId> {
        match device {
            InputDevice::Arrows => self.arrow_key_player,
            InputDevice::Wasd => self.wasd_player,
            InputDevice::Pad(i) => self.controller_a_players[i as usize],
        }
    }

    // Creates a player bound to this device, None if the device already has one or the game is full.
    pub fn join(&mut self,
            device: InputDevice,
            timeline: &mut Timeline,
            players_local: &mut EntityContainer<PlayerLocal>,
            outfit_switchers: &EntityContainer<OutfitSwitcher>) -> Option<PlayerId>
    {
        let (registration, controller_id) = match device {
            InputDevice::Arrows => (&mut self.arrow_key_player, None),
            InputDevice::Wasd => (&mut self.wasd_player, None),
            InputDevice::Pad(i) => (&mut self.controller_a_players[i as usize], Some(i)),
        };

        if registration.is_some() {
            return None;
        }

        let mut player_inputs = PlayerInputs::default();
        let mut new_players = Vec::new();
        Self::create_player(registration, Input::None, &mut player_inputs, timeline, players_local, outfit_switchers, &mut new_players, controller_id, None)
    }

    pub fn tick(&mut self,
            timeline: &mut Timeline,
            players_local: &mut EntityContainer<PlayerLocal>,
            outfit_switchers: &EntityContainer<OutfitSwitcher>) -> (PlayerInputs, Vec<PlayerId>)
    {
        let mut player_inputs = PlayerInputs::default();
        let mut new_players = Vec::new();

        {
            let arrow_input = crate::input::arrow_game_input();
            if !self.joins_disabled || self.arrow_key_player.is_some() {
                Self::process_input(&mut self.arrow_key_player, arrow_input, &mut player_inputs, timeline, players_local, outfit_switchers, &mut new_players, None, None);
            }
        }

        {
            let wasd_input = crate::input::wasd_game_input();
            if !self.joins_disabled || self.wasd_player.is_some() {
                Self::process_input(&mut self.wasd_player, wasd_input, &mut player_inputs, timeline, players_local, outfit_switchers, &mut new_players, None, None);
            }
        }

        if (crate::input::using_steam_input()) {
            #[cfg(feature = "steam")]
            unsafe {
                for i in 0..crate::steam::g_controller_count {
                    let controller_id = crate::steam::g_connected_controllers[i];
                    let input = crate::steam::read_game_input(controller_id);

                    if let Some(i) = self.steam_input_players.find(controller_id) {
                        let pid = self.steam_input_players.inner[i].1.unwrap();
                        if let Some(player) = players_local.inner.iter_mut().find(|x| x.player_id == pid) {
                            player.update_inputs(&*timeline, &mut player_inputs, input);
                        }
                    }
                    else {
                        if input != Input::None && !self.joins_disabled {
                            if let Some(i) = self.steam_input_players.find_next_free() {
                                let mut registration = None;
                                if let Some(pid) = Self::create_player(&mut registration, input, &mut player_inputs, timeline, players_local, outfit_switchers, &mut new_players, None, Some(controller_id)) {
                                    self.steam_input_players.inner[i] = (controller_id, Some(pid));
                                }
                            }
                            else {
                                crate::console::err("Too many steam controllers, could not register");
                                debug_assert!(false);
                            }
                        }
                    }
                }
            }
        }
        else {
            for gamepad_id in 0..4
            {
                let gamepad_input = crate::input::game_input_controller_raylib(gamepad_id);
                if !self.joins_disabled || self.controller_a_players[gamepad_id as usize].is_some() {
                    Self::process_input(&mut self.controller_a_players[gamepad_id as usize], gamepad_input, &mut player_inputs, timeline, players_local, outfit_switchers, &mut new_players, Some(gamepad_id), None);
                }
            }
        }

        if let Some(search) = self.bot_search.as_mut() {
            let _b = crate::timed_block!("Bots");
            let params = crate::bot_config::bot_config().to_params();
            for bot in self.bots.iter_mut() {
                bot.params = params;
                let input = search.think(bot, timeline.top_state(), timeline.map());
                let mut registration = Some(bot.player_id);
                Self::process_input(&mut registration, input, &mut player_inputs, timeline, players_local, outfit_switchers, &mut new_players, None, None);
            }
        }

        (player_inputs, new_players)
    }

    pub fn process_input(
        id_registration: &mut Option<PlayerId>,
        input: Input,
        player_inputs: &mut PlayerInputs,
        timeline: &mut Timeline,
        players_local: &mut EntityContainer<PlayerLocal>,
        outfit_switchers: &EntityContainer<OutfitSwitcher>,
        new_players: &mut Vec<PlayerId>,
        controller_id: Option<i32>,
        steam_controller_id: Option<u64>) {
        if let Some(pid) = *id_registration {
            if let Some(player) = players_local.inner.iter_mut().find(|x| x.player_id == pid) {
                player.update_inputs(&*timeline, player_inputs, input);
            }
        }
        else if input != Input::None{
            Self::create_player(id_registration, input, player_inputs, timeline, players_local, outfit_switchers, new_players, controller_id, steam_controller_id);
        }
    }

    pub fn create_player(
        id_registration: &mut Option<PlayerId>,
        input: Input,
        player_inputs: &mut PlayerInputs,
        timeline: &mut Timeline,
        players_local: &mut EntityContainer<PlayerLocal>,
        outfit_switchers: &EntityContainer<OutfitSwitcher>,
        new_players: &mut Vec<PlayerId>,
        controller_id: Option<i32>,
        steam_controller_id: Option<u64>) -> Option<PlayerId> {

        let top = timeline.top_state();
        if let Some(new_id) = top.player_states.next_free() {
            *id_registration = Some(new_id);

            // @Hack The old Timeline's history length (it kept 512 states), so joins spawn where they always have.
            let history_len = (timeline.top_frame() as u64 + 1).min(512);
            let rand = FroggyRand::new(history_len);
            let new_skin = Skin::rand_not_overlapping(rand, &players_local.inner, &outfit_switchers.inner);
            let pos = lobby_spawn_pos_no_overlapping(rand, &players_local.inner);

            timeline.add_player(new_id, Pos::Coord(pos));


            let top = timeline.top_state();
            let player_state = top.player_states.get(new_id).unwrap().to_public(top.get_round_id(), top.frame_id, timeline.map(), &top.rules_state.fst);
            let player_local = players_local.create(Pos::Absolute(V2::default()));
            player_local.set_from(&player_state);
            player_local.update_inputs(&*timeline, player_inputs, input);
            player_local.skin = new_skin;
            player_local.controller_id = controller_id;
            player_local.steam_controller_id = steam_controller_id;

            new_players.push(new_id);

            Some(player_local.player_id)
        }
        else {
            console::info("Unable to create another player");
            None
        }
    }
}

#[derive(Debug, Clone)]
pub struct Skin {
    pub player_skin: PlayerSkin,
    pub sprite: &'static str,
    pub dead_sprite: &'static str,
    pub dialogue_sprite: &'static str,
    pub color : raylib_sys::Color,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumString)]
#[strum(ascii_case_insensitive)]
pub enum PlayerSkin {
    Frog,
    Bird,
    Snake,
    Duck,
    Mouse,
    Wosh,
    FrogAlt,
    Frog3,
    Sausage,
}

pub const g_all_skins: [PlayerSkin; 9] = [
    PlayerSkin::Frog,
    PlayerSkin::Bird,
    PlayerSkin::Snake,
    PlayerSkin::Duck,
    PlayerSkin::Mouse,
    PlayerSkin::Wosh,
    PlayerSkin::FrogAlt,
    PlayerSkin::Frog3,
    PlayerSkin::Sausage,
];

impl Default for Skin {
    fn default() -> Self {
        Self::from_enum(PlayerSkin::Frog)
    }
}

fn lobby_spawn_pos_no_overlapping(rand: FroggyRand, existing: &[PlayerLocal]) -> CoordPos {
    let mut options = Vec::new();
    // Not very efficient but doesnt need to be.
    for x in 7..12 {
        for y in 7..12 {
            options.push(CoordPos::new(x, y))
        }
    }

    for player in existing {
        // @Buggy
        // Rough conversion to coordpos, may occcaassionally put someone on top of another, but should usually be fine
        if let Some((idx, _)) = options.iter().enumerate().find(|(_, pos)| **pos == CoordPos::new(player.pos.x.round() as i32, player.pos.y.round() as i32)) {
            options.remove(idx);
        }
    }

    *rand.choose("pos", &options)
}

impl Skin {
    pub fn rand_not_overlapping(rand: FroggyRand, existing: &[PlayerLocal], switchers: &[OutfitSwitcher]) -> Skin {
        //return Self::from_enum(PlayerSkin::Sausage);

        let mut options: Vec<PlayerSkin> = g_all_skins.iter().cloned().collect();
        for player in existing {
            if let Some((idx, _)) = options.iter().enumerate().find(|(_, skin)| **skin == player.skin.player_skin) {
                options.remove(idx);
            }
        }

        for switcher in switchers {
            if let Some((idx, _)) = options.iter().enumerate().find(|(_, skin)| **skin == switcher.skin) {
                options.remove(idx);
            }
        }

        if (options.len() == 0) {
            // Failure case, fall back to just frog :(
            return Self::from_enum(PlayerSkin::Frog);
        }

        Self::from_enum(*rand.choose("skin", &options))
    }

    pub fn from_enum(player_skin: PlayerSkin) -> Self {
        match player_skin {
            PlayerSkin::Frog => Self {
                player_skin,
                sprite: "frog",
                dead_sprite: "frog_dead",
                dialogue_sprite: "frog_dialogue",
                color: crate::FROG,
            },
            PlayerSkin::Bird => Self {
                player_skin,
                sprite: "bird",
                dead_sprite: "bird_dead",
                dialogue_sprite: "bird_dialogue_cute",
                color: crate::BIRD,
            },
            PlayerSkin::Snake => Self {
                player_skin,
                sprite: "snake",
                dead_sprite: "snake_dead",
                dialogue_sprite: "snake_dialogue",
                color: crate::SNAKE,
            },
            PlayerSkin::Duck => Self {
                player_skin,
                sprite: "duck",
                dead_sprite: "duck_dead",
                dialogue_sprite: "duck_dialogue",
                color: crate::DUCK,
            },
            PlayerSkin::Mouse => Self {
                player_skin,
                sprite: "mouse",
                dead_sprite: "mouse_dead",
                dialogue_sprite: "mouse_dialogue_cute",
                color: crate::MOUSE,
            },
            PlayerSkin::Wosh => Self {
                player_skin,
                sprite: "woshette",
                dead_sprite: "woshette_dead",
                dialogue_sprite: "woshette_dialogue",
                color: crate::WOSH,
            },
            PlayerSkin::FrogAlt => Self {
                player_skin,
                sprite: "frog_alt",
                dead_sprite: "frog_alt_dead",
                dialogue_sprite: "frog_alt_dialogue",
                color: crate::FROG_ALT,
            },
            PlayerSkin::Frog3 => Self {
                player_skin,
                sprite: "frog_3",
                dead_sprite: "frog_3_dead",
                dialogue_sprite: "frog_3_dialogue",
                color: crate::FROG_3,
            },
            PlayerSkin::Sausage => Self {
                player_skin,
                sprite: "sausage",
                dead_sprite: "sausage_dead",
                dialogue_sprite: "sausage_dialogue",
                color: crate::SAUSAGE,
            },
        }
    }
}

impl PlayerLocal {
    // Whether draw draws anything.
    pub fn is_drawn(&self) -> bool {
        self.alive_state != AliveState::NotInGame && self.visible && !self.created_corpse
    }

    // Where the antenna grows from: the skin's offset on the sprite as draw draws it.
    pub fn antenna_root(&self) -> V2 {
        let sprite_pos = V2::new(self.pos.x * 8.0, self.pos.y * 8.0 - 2.0 + self.water_drop);
        crate::antenna::root_for(self.skin.player_skin, sprite_pos)
    }

    // The outline of the player's sprite as draw draws it.
    pub fn draw_outline(&self, col: raylib_sys::Color) {
        sprites::draw_outline_with_flip(&self.skin.sprite, self.image_index as usize, self.pos.x * 8.0, self.pos.y * 8.0 - 2.0 + self.water_drop, self.x_flip, col);
    }

    // Where draw draws the sprite: top left and size, in pixels.
    pub fn sprite_rect(&self) -> (V2, V2) {
        let sprite = sprites::get_sprite(self.skin.sprite)[self.image_index as usize];
        (V2::new(self.pos.x * 8.0, self.pos.y * 8.0 - 2.0 + self.water_drop), V2::new(sprite.width as f32, sprite.height as f32))
    }

    pub fn new(entity_id: i32, pos: V2,) -> Self {
        Self {
            entity_id,
            player_id: PlayerId(0),
            pos,
            moving: false,
            x_flip: false,
            image_index: 0,
            buffered_input: Input::None,
            created_corpse: false,
            corpse_round: 0,
            corpse_entity: None,
            smooth_late_hops: false,
            hop_from: V2::default(),
            hop_ticks: 0.0,
            hop_seen_target: V2::default(),
            hop_seen_remaining: 0,
            created_crowns: false,
            t: 0,
            skin: Skin::default(),
            visible: true,
            controller_id: None,
            steam_controller_id: None,
            alive_state: AliveState::NotInGame,
            water_drop: 0.0,
            antenna: None,
        }
    }

    pub fn reset(&mut self) {
        self.created_corpse = false;
        self.created_crowns = false;
        self.visible = true;
    }

    pub fn set_from(&mut self, state: &PlayerStatePublic) {
        self.player_id = PlayerId(state.id);
        self.pos = V2::new(state.x as f32, state.y as f32);
    }

    pub fn update_inputs(&mut self, timeline: &Timeline, player_inputs: &mut PlayerInputs, input: Input) {
        if (input != Input::None) {
            self.buffered_input = input;

        }

        if (input == Input::Left) {
            self.x_flip = true;
        }

        if (input == Input::Right) {
            self.x_flip = false;
        }

        let top = timeline.top_state();
        if (top.player_states.get(self.player_id).map(|x| x.can_move()).unwrap_or(false)) {
            player_inputs.set(self.player_id, self.buffered_input);
            self.buffered_input = Input::None;
        }
    }

    pub fn tick(
        &mut self,
        player_state: &PlayerStatePublic,
        alive_state: AliveState,
        timeline: &Timeline,
        visual_effects: &mut VisualEffects,
        bigtext: &mut BigTextController,
        dust: &mut EntityContainer<Dust>,
        bubbles: &mut EntityContainer<Bubble>,
        corpses: &mut EntityContainer<Corpse>,
        crowns: &mut EntityContainer<Crown>,
        outfit_switchers: &mut EntityContainer<OutfitSwitcher>
    ) {
        self.alive_state = alive_state;
        if (alive_state == AliveState::NotInGame) {
            return;
        }

        self.t += 1;

        if let CrossyRulesetFST::EndWinner(state) = &timeline.top_state().rules_state.fst {
            if (state.winner_id != self.player_id) {
                self.visible = false;
                return;
            }
        }

        let x0 = player_state.x as f32;
        let y0 = player_state.y as f32;

        let mut x: f32 = 0.0;
        let mut y: f32 = 0.0;
        if (player_state.moving) {
            let tt = (player_state.remaining_move_ticks as f32 / MOVE_TICKS as f32);
            let mut lerp_t = 1.0 - tt;

            let x1 = player_state.t_x as f32;
            let y1 = player_state.t_y as f32;

            let mut x0 = x0;
            let mut y0 = y0;
            if self.smooth_late_hops {
                // A new hop: not moving before, more ticks left than last time, or another target (a target on a
                // log moves, but less than half a tile a tick).
                let remaining = player_state.remaining_move_ticks;
                let target = V2::new(x1, y1);
                let new_hop = !self.moving
                    || remaining > self.hop_seen_remaining
                    || diff(target.y, self.hop_seen_target.y) > 0.5
                    || diff(target.x, self.hop_seen_target.x) > 0.5;
                if new_hop {
                    self.hop_from = self.pos;
                    self.hop_ticks = remaining.max(1) as f32;
                }
                self.hop_seen_target = target;
                self.hop_seen_remaining = remaining;

                x0 = self.hop_from.x;
                y0 = self.hop_from.y;
                lerp_t = 1.0 - remaining as f32 / self.hop_ticks;
            }

            //self.image_index = (self.image_index + 1);
            //if (self.image_index >= PLAYER_FRAME_COUNT) {
            //    self.image_index = PLAYER_FRAME_COUNT - 1;
            //}

            // @Perf
            let sprite_count = sprites::get_sprite(self.skin.sprite).len();
            self.image_index = 1 + (lerp_t * ((sprite_count - 2) as f32)).floor() as i32;

            x = x0 + lerp_t * (x1 - x0);
            y = y0 + lerp_t * (y1 - y0);
        }
        else {
            let new_p = lerp_snap(self.pos.x, self.pos.y, x0, y0);
            x = new_p.x;
            y = new_p.y;

            let delta = 8.0 * 0.01;
            if (diff(x, self.pos.x) > delta || diff(y, self.pos.y) > delta) {
                self.image_index = (self.image_index + 1) % PLAYER_FRAME_COUNT;
            }
            else {
                self.image_index = 0;
            }

            let mut remove_id = None;
            for switcher in outfit_switchers.inner.iter() {
                if player_state.x.round() as i32 == switcher.pos.x && player_state.y == switcher.pos.y {
                    // Change outfit!
                    self.skin = Skin::from_enum(switcher.skin);
                    bigtext.trigger_dialogue(&self.skin, self.pos * 8.0);
                    visual_effects.screenshake();
                    visual_effects.whiteout();
                    audio::play("car");
                    remove_id = Some(switcher.id);
                }
            }

            if let Some(id) = remove_id {
                outfit_switchers.delete_entity_id(id);
            }
        }

        if (player_state.moving && !self.moving) {
            // @Hack
            let sound = match self.player_id.0 {
                1 => "move1",
                2 => "move2",
                3 => "move3",
                4 => "move4",
                _ => "move_alt",
            };
            audio::play(sound);

            if (player_state.pushing >= 0) {
                audio::play("push");
                visual_effects.set_gamepad_vibration(self.controller_id, self.steam_controller_id);
            }

            if (player_state.pushed_by >= 0) {
                visual_effects.set_gamepad_vibration(self.controller_id, self.steam_controller_id);
            }

            // Started moving, do effects.
            let rand = FroggyRand::from_hash((self.player_id.0, self.t));
            let particles = crate::entities::particles_config();
            for i in 0..particles.hop_dust_count {
                let rand = rand.subrand(i);
                create_dust(rand, dust, particles.hop_dust_offset, self.pos * 8.0 + V2::new(4.0, 4.0));
            }
        }

        // Alive again in the round it died in: only a rollback does that (a networked game predicted a death that
        // didn't happen). The player's back and the corpse goes; the sound and shake have been and gone.
        let round_id = timeline.top_state().get_round_id();
        if (alive_state == AliveState::Alive && self.created_corpse && round_id == self.corpse_round) {
            self.created_corpse = false;
            if let Some(corpse) = self.corpse_entity.take() {
                corpses.delete_entity_id(corpse);
            }
            console::info(&format!("net: a rollback undid {:?}'s death", self.player_id));
        }

        if (alive_state == AliveState::Dead && !self.created_corpse) {
            self.created_corpse = true;
            self.corpse_round = round_id;
            self.corpse_entity = self.kill_animation(visual_effects, Some(player_state), timeline, corpses, bubbles);
        }

        if (!self.created_crowns) {
            self.created_crowns = true;
            let winner_counts = timeline.top_state().rules_state.fst.winner_counts();
            let count = winner_counts.get(self.player_id).map(|x| *x).unwrap_or(0) as usize;
            for i in 0..count {
                let crown = crowns.create(Pos::Absolute(self.pos));
                crown.owner = self.player_id;
                crown.offset_i =  i;
                let particles = crate::entities::particles_config();
                crown.t_visible = particles.crown_stagger_frames * i as i32;
                crown.t_max = particles.crown_lifetime - particles.crown_stagger_frames * i as i32;
            }
        }

        for crown in crowns.inner.iter_mut() {
            if (crown.owner != self.player_id) {
                continue;
            }

            let x_off = if self.x_flip {
                //-1.0
                0.0
            }
            else {
                1.0
            };

            crown.pos = self.pos * 8.0 + V2::new(x_off, -8.0 * crown.offset_i as f32 - 7.0 + self.water_drop);
        }

        self.pos.x = x;
        self.pos.y = y;
        self.moving = player_state.moving;
    }

    // The corpse's entity id, if it leaves one (hit by a car).
    pub fn kill_animation(&self, visual_effects: &mut VisualEffects, player_state: Option<&PlayerStatePublic>, timeline: &Timeline, corpses: &mut EntityContainer<Corpse>, bubbles: &mut EntityContainer<Bubble>) -> Option<i32> {
        //let target_pos = V2::new((player_state.t_x * 8.0) as f32, player_state.t_y as f32 * 8.0);
        let (corpse_pos, y) = if let Some(player_state) = player_state {
            let pos = if player_state.moving {
                V2::new(player_state.t_x as f32, player_state.t_y as f32) * 8.0
            }
            else {
                V2::new(player_state.x as f32, player_state.y as f32) * 8.0
            };
            (pos, player_state.y)
        }
        else {
            (self.pos * 8.0, self.pos.y.round() as i32)
        };

        let top_state = timeline.top_state();
        let row = timeline.map().get_row(top_state.rules_state.fst.get_round_id(), y);
        let mut corpse_entity = None;
        match row.row_type {
            RowType::River(_) | RowType::LobbyRiver => {
                // Drowning.
                let rand = FroggyRand::from_hash((self.player_id.0, self.t));
                let particles = crate::entities::particles_config();
                for i in 0..particles.drown_bubble_count {
                    let rand = rand.subrand(i);
                    let bubble_off = rand.gen_args("off", particles.drown_bubble_offset);
                    let bubble_dir = rand.gen_unit("dir") * std::f32::consts::TAU;
                    let pos = corpse_pos + V2::new(4.0, 4.0) + V2::norm_from_angle(bubble_dir) * bubble_off;
                    let bubble_part = bubbles.create(Pos::Absolute(pos));
                    bubble_part.image_index = rand.gen_usize_range("frame", 0, 3) as i32;
                    bubble_part.scale = rand.gen_args("scale", particles.drown_bubble_scale);
                }

                audio::play("drown");
                audio::play("drown_bubbles");
            },
            _ => {
                // Hit by car.
                let corpse = corpses.create(Pos::Absolute(corpse_pos));
                corpse.skin = self.skin.clone();
                corpse_entity = Some(corpse.id);
                audio::play("car");
            }
        }

        visual_effects.screenshake();
        visual_effects.whiteout();
        visual_effects.set_gamepad_vibration(self.controller_id, self.steam_controller_id);
        corpse_entity
    }
}

impl IsEntity for PlayerLocal {
    fn create(e: Entity) -> Self {
        Self::new(e.id, e.pos.get_abs())
    }

    fn get(&self) -> Entity {
        Entity {
            id: self.entity_id,
            entity_type: EntityType::Player,
            pos: Pos::Absolute(self.pos),
        }
    }

    fn set_pos(&mut self, pos : Pos) {
        if let Pos::Absolute(p) = pos {
            self.pos = p;
        }
    }

    fn get_depth(&self) -> i32 {
        self.pos.y as i32 * 8
    }

    fn tick_visuals(&mut self) {
        if self.antenna.is_some() {
            let root = self.antenna_root();
            let x_flip = self.x_flip;
            if let Some(antenna) = self.antenna.as_mut() {
                antenna.tick(root, x_flip);
            }
        }
    }

    fn draw(&self) {
        if !self.is_drawn() {
            return;
        }

        sprites::draw("shadow", 0, self.pos.x * 8.0, self.pos.y * 8.0 + self.water_drop);

        // Behind the player.
        if let Some(antenna) = self.antenna.as_ref() {
            antenna.draw(self.moving);
        }

        //if (self.image_index != 0) {
        //    println!("image index {}", self.image_index);
        //}
        sprites::draw_with_flip(&self.skin.sprite, self.image_index as usize, self.pos.x * 8.0, self.pos.y * 8.0 - 2.0 + self.water_drop, self.x_flip);

        //export const hat_offsets = [
        //    [3, 4, 2, 1, 2, 2],
        //]
        //sprites::draw_with_flip("wizard_hat", 0, self.pos.x * 8.0, self.pos.y * 8.0 - 8.0 + 1.0, self.x_flip);
    }
}