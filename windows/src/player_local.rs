use crossy_multi_core::{bot::{Bot, BotSearch}, crossy_ruleset::{AliveState, CrossyRulesetFST}, map::RowType, math::V2, player::{PlayerStatePublic, MOVE_TICKS}, player_id_map::MAX_PLAYERS, skin::{PlayerSkin, ALL_SKINS}, GameState, Input, Join, PlayerId, PlayerInputs, Pos};
use crossy_rollback::{PeerId, Timeline};
use froggy_rand::FroggyRand;

use crate::{audio, bigtext::BigTextController, client::VisualEffects, console, diff, entities::{Bubble, Corpse, Crown, Entity, EntityContainer, EntityType, IsEntity, OutfitSwitcher}, hop_drawing::{ConstantHop, HopDrawing}, input::InputDevice, lerp_snap, sprites};

#[derive(Debug)]
pub struct PlayerLocal {
    pub entity_id: i32,
    pub player_id: PlayerId,
    pub pos: V2,
    pub moving: bool,
    pub x_flip: bool,
    pub image_index: i32,
    pub buffered_input: Input,
    // Dead (reactions.rs): no longer drawn, a corpse or bubbles instead.
    pub created_corpse: bool,
    // Networked games: how hops are drawn (hop_drawing.rs). Smooth: a hop first seen late (its input arrived after
    // it started) is drawn from where the player was to the target over the ticks it has left, instead of jumping
    // in partway. The hop being drawn: its start, ticks, and (to tell a new one) the target and ticks left last
    // seen. Constant: constant_hop.
    pub hop_drawing: HopDrawing,
    pub hop_from: V2,
    pub hop_ticks: f32,
    pub hop_seen_target: V2,
    pub hop_seen_remaining: u32,
    pub constant_hop: ConstantHop,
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

// Which players this machine drives, and with what: each device (keys or a pad) or bot bound to one of its slots.
// A player's id is its owner (peer 0's slots in a local game: crossy_rollback::player_id). Joining is an input: a
// press on a device with no player (or add_bot, add_player, start_round) binds a free slot and asks the simulation
// to join it (PlayerInputs::joins). The simulation decides (it may be full), and picks the skin and where they
// appear; the client makes the player's entity once the player's in the state (Client::create_player_entities).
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

    // Joins asked for between ticks (console commands, bots): they go in the next tick's inputs.
    pending_joins: Vec<Join>,

    // The machine's peer: its slots are its players' ids (PeerId(0) in a local game).
    pub peer: PeerId,
    // A networked game's --net-device: only this device joins (pads reach every window on the PC).
    pub only_device: Option<InputDevice>,
}

impl PlayerInputController {
    // A slot for a new player: this machine's first without one in the game, bound, or about to join. None if the
    // game's full.
    fn free_player(&self, state: &GameState) -> Option<PlayerId> {
        if state.player_states.count_populated() + self.pending_joins.len() >= MAX_PLAYERS {
            return None;
        }
        for slot in 0..crossy_rollback::MAX_LOCAL_PLAYERS {
            let id = crossy_rollback::player_id(self.peer, slot);
            if !state.player_states.contains(id) && !self.is_bound(id) {
                return Some(id);
            }
        }
        None
    }

    fn is_bound(&self, id: PlayerId) -> bool {
        if self.arrow_key_player == Some(id) || self.wasd_player == Some(id) {
            return true;
        }
        for i in 0..4 {
            if self.controller_a_players[i] == Some(id) || self.controller_b_players[i] == Some(id) {
                return true;
            }
        }
        #[cfg(feature = "steam")]
        if self.steam_input_players.find_value(id).is_some() {
            return true;
        }
        if self.has_bot(id) {
            return true;
        }
        for join in self.pending_joins.iter() {
            if join.player == id {
                return true;
            }
        }
        false
    }

    // Joins a player driven by a bot (in the next tick). None if the game is full.
    pub fn add_bot(&mut self, state: &GameState) -> Option<PlayerId> {
        let player_id = self.free_player(state)?;
        self.pending_joins.push(Join { player: player_id, bot: true });
        if self.bot_search.is_none() {
            self.bot_search = Some(Box::new(BotSearch::new()));
        }
        self.bots.push(Bot::new(player_id, crate::bot_config::bot_config().to_params()));
        Some(player_id)
    }

    // Joins a player nothing drives (in the next tick). None if the game is full.
    pub fn add_player(&mut self, state: &GameState) -> Option<PlayerId> {
        let player_id = self.free_player(state)?;
        self.pending_joins.push(Join { player: player_id, bot: false });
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

    pub fn bots(&self) -> &[Bot] {
        &self.bots
    }

    // Whatever drives a player stops: it's gone from the game.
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

    // After a tick: whatever was driving a player that isn't in the game (they left or drowned in the lobby, or
    // their join was turned away) stops, so its device can join again.
    pub fn unbind_missing(&mut self, state: &GameState) {
        let mut bound = Vec::new();
        bound.push(self.arrow_key_player);
        bound.push(self.wasd_player);
        for i in 0..4 {
            bound.push(self.controller_a_players[i]);
            bound.push(self.controller_b_players[i]);
        }
        #[cfg(feature = "steam")]
        for i in 0..self.steam_input_players.inner.len() {
            bound.push(self.steam_input_players.inner[i].1);
        }
        for bot in self.bots.iter() {
            bound.push(Some(bot.player_id));
        }
        for id in bound {
            if let Some(id) = id {
                if !state.player_states.contains(id) {
                    self.remove(id);
                }
            }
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

    // The pad (raylib's, or Steam Input's) driving a player, for rumble.
    pub fn controller_ids(&self, player_id: PlayerId) -> (Option<i32>, Option<u64>) {
        for i in 0..4 {
            if self.controller_a_players[i] == Some(player_id) {
                return (Some(i as i32), None);
            }
        }
        #[cfg(feature = "steam")]
        if let Some(i) = self.steam_input_players.find_value(player_id) {
            return (None, Some(self.steam_input_players.inner[i].0));
        }
        (None, None)
    }

    // Binds a device with no player to a free slot and asks for it to join (in the next tick). None if the device
    // already has one or the game is full.
    pub fn join(&mut self, device: InputDevice, state: &GameState) -> Option<PlayerId> {
        if self.player_for_device(device).is_some() {
            return None;
        }
        let player_id = self.free_player(state)?;
        self.bind(device, player_id);
        self.pending_joins.push(Join { player: player_id, bot: false });
        Some(player_id)
    }

    pub fn pending_join_count(&self) -> usize {
        self.pending_joins.len()
    }

    // Puts the joins asked for since the last tick in a tick's inputs.
    pub fn take_pending_joins(&mut self, player_inputs: &mut PlayerInputs) {
        player_inputs.joins.append(&mut self.pending_joins);
    }

    // A device's press this tick: its player's input, or, with no player, a join (the joining press moves the new
    // player on the same tick).
    fn press(&mut self, device: InputDevice, input: Input, player_inputs: &mut PlayerInputs, timeline: &Timeline, players_local: &mut EntityContainer<PlayerLocal>) {
        if let Some(player_id) = self.player_for_device(device) {
            press_player(player_id, input, player_inputs, timeline, players_local);
            return;
        }
        if input == Input::None {
            return;
        }
        if let Some(only) = self.only_device {
            if only != device {
                return;
            }
        }
        if let Some(player_id) = self.free_player(timeline.top_state()) {
            self.bind(device, player_id);
            player_inputs.joins.push(Join { player: player_id, bot: false });
            player_inputs.set(player_id, input);
        }
        else {
            console::info("Unable to create another player");
        }
    }

    pub fn tick(&mut self,
            timeline: &mut Timeline,
            players_local: &mut EntityContainer<PlayerLocal>) -> PlayerInputs
    {
        let mut player_inputs = PlayerInputs::default();
        self.take_pending_joins(&mut player_inputs);

        self.press(InputDevice::Arrows, crate::input::arrow_game_input(), &mut player_inputs, timeline, players_local);
        self.press(InputDevice::Wasd, crate::input::wasd_game_input(), &mut player_inputs, timeline, players_local);

        if (crate::input::using_steam_input()) {
            #[cfg(feature = "steam")]
            unsafe {
                for i in 0..crate::steam::g_controller_count {
                    let controller_id = crate::steam::g_connected_controllers[i];
                    let input = crate::steam::read_game_input(controller_id);

                    if let Some(i) = self.steam_input_players.find(controller_id) {
                        let pid = self.steam_input_players.inner[i].1.unwrap();
                        press_player(pid, input, &mut player_inputs, timeline, players_local);
                    }
                    else if input != Input::None && self.only_device.is_none() {
                        match (self.steam_input_players.find_next_free(), self.free_player(timeline.top_state())) {
                            (Some(i), Some(player_id)) => {
                                self.steam_input_players.inner[i] = (controller_id, Some(player_id));
                                player_inputs.joins.push(Join { player: player_id, bot: false });
                                player_inputs.set(player_id, input);
                            }
                            (None, _) => {
                                crate::console::err("Too many steam controllers, could not register");
                                debug_assert!(false);
                            }
                            (_, None) => {
                                console::info("Unable to create another player");
                            }
                        }
                    }
                }
            }
        }
        else {
            for gamepad_id in 0..4 {
                let gamepad_input = crate::input::game_input_controller_raylib(gamepad_id);
                self.press(InputDevice::Pad(gamepad_id), gamepad_input, &mut player_inputs, timeline, players_local);
            }
        }

        if let Some(search) = self.bot_search.as_mut() {
            let _b = crate::timed_block!("Bots");
            let params = crate::bot_config::bot_config().to_params();
            for bot in self.bots.iter_mut() {
                bot.params = params;
                let input = search.think(bot, timeline.top_state(), timeline.map());
                press_player(bot.player_id, input, &mut player_inputs, timeline, players_local);
            }
        }

        player_inputs
    }
}

// A press for a player this machine drives: buffered on its entity until it can move.
fn press_player(player_id: PlayerId, input: Input, player_inputs: &mut PlayerInputs, timeline: &Timeline, players_local: &mut EntityContainer<PlayerLocal>) {
    for player in players_local.inner.iter_mut() {
        if player.player_id == player_id {
            player.update_inputs(timeline, player_inputs, input);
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

// A skin by name, any case (the console's skin command).
pub fn parse_skin(name: &str) -> Option<PlayerSkin> {
    for skin in ALL_SKINS {
        if format!("{:?}", skin).eq_ignore_ascii_case(name) {
            return Some(skin);
        }
    }
    None
}

impl Default for Skin {
    fn default() -> Self {
        Self::from_enum(PlayerSkin::Frog)
    }
}

impl Skin {
    pub fn rand_not_overlapping(rand: FroggyRand, existing: &[PlayerLocal], switchers: &[OutfitSwitcher]) -> Skin {
        //return Self::from_enum(PlayerSkin::Sausage);

        let mut options: Vec<PlayerSkin> = ALL_SKINS.iter().cloned().collect();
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
            hop_drawing: HopDrawing::Raw,
            hop_from: V2::default(),
            hop_ticks: 0.0,
            hop_seen_target: V2::default(),
            hop_seen_remaining: 0,
            constant_hop: ConstantHop::default(),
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

    // A new round or the lobby. created_corpse is cleared by a reaction (react_to_round_start, reactions.rs).
    pub fn reset(&mut self) {
        self.created_crowns = false;
        self.visible = true;
        self.constant_hop.reset();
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
        view: &GameState,
        committed: &GameState,
        visual_effects: &mut VisualEffects,
        bigtext: &mut BigTextController,
        crowns: &mut EntityContainer<Crown>,
        outfit_switchers: &mut EntityContainer<OutfitSwitcher>
    ) {
        self.alive_state = alive_state;
        if (alive_state == AliveState::NotInGame) {
            return;
        }

        self.t += 1;

        if let CrossyRulesetFST::EndWinner(state) = &committed.rules_state.fst {
            if (state.winner_id != self.player_id) {
                self.visible = false;
                return;
            }
        }

        let x0 = player_state.x as f32;
        let y0 = player_state.y as f32;

        let mut x: f32 = 0.0;
        let mut y: f32 = 0.0;

        // The hop being drawn, if any: where the player is along it, and how far through (for the sprite's frame).
        let mut drawn_hop: Option<(V2, f32)> = None;
        if self.hop_drawing == HopDrawing::Constant {
            if self.constant_hop.tick(player_state, view.frame_id, self.pos) {
                drawn_hop = Some((self.constant_hop.pos(), self.constant_hop.progress));
            }
        }
        else if (player_state.moving) {
            let tt = (player_state.remaining_move_ticks as f32 / MOVE_TICKS as f32);
            let mut lerp_t = 1.0 - tt;

            let x1 = player_state.t_x as f32;
            let y1 = player_state.t_y as f32;

            let mut x0 = x0;
            let mut y0 = y0;
            if self.hop_drawing == HopDrawing::Smooth {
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

            drawn_hop = Some((V2::new(x0 + lerp_t * (x1 - x0), y0 + lerp_t * (y1 - y0)), lerp_t));
        }

        // Facing: a player's own sideways hop turns them that way as it starts (pushes don't). Players whose input is
        // read here also turn on the press (update_inputs), before any hop and mid-hop; other windows' players only
        // turn this way.
        let turn = if self.hop_drawing == HopDrawing::Constant {
            self.constant_hop.facing()
        }
        else if player_state.moving && player_state.remaining_move_ticks == MOVE_TICKS && crate::hop_drawing::own_hop(player_state) {
            crate::hop_drawing::facing((player_state.t_x - player_state.x) as f32)
        }
        else {
            None
        };
        if let Some(x_flip) = turn {
            self.x_flip = x_flip;
        }

        if let Some((pos, lerp_t)) = drawn_hop {
            // @Perf
            let sprite_count = sprites::get_sprite(self.skin.sprite).len();
            self.image_index = 1 + (lerp_t * ((sprite_count - 2) as f32)).floor() as i32;

            x = pos.x;
            y = pos.y;
        }
        else {
            // Standing (constant length hops: or still hopping in the simulation, between drawn hops).
            let (x0, y0) = if self.hop_drawing == HopDrawing::Constant {
                let p = crate::hop_drawing::sim_pos(player_state);
                (p.x, p.y)
            }
            else {
                (x0, y0)
            };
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
                if !player_state.moving && player_state.x.round() as i32 == switcher.pos.x && player_state.y == switcher.pos.y {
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

        // Hops (sound, dust) and deaths (corpse, sound, shake) are reactions: reactions.rs.

        if (!self.created_crowns) {
            self.created_crowns = true;
            let winner_counts = committed.rules_state.fst.winner_counts();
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
        self.moving = drawn_hop.is_some();
    }

    // The corpse's entity id, if it leaves one (hit by a car).
    // At the frame they died (state, frame): randomness is keyed by the frame, so every peer shows the same.
    pub fn kill_animation(&self, visual_effects: &mut VisualEffects, player_state: Option<&PlayerStatePublic>, state: &GameState, map: &crossy_multi_core::map::Map, frame: u32, corpses: &mut EntityContainer<Corpse>, bubbles: &mut EntityContainer<Bubble>) -> Option<i32> {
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

        let row = map.get_row(state.rules_state.fst.get_round_id(), y);
        let mut corpse_entity = None;
        match row.row_type {
            RowType::River(_) | RowType::LobbyRiver => {
                // Drowning.
                let rand = FroggyRand::from_hash((self.player_id.0, frame));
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