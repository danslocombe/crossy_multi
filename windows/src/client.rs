use crossy_multi_core::{crossy_ruleset::{CrossyRulesetFST, GameConfig, RulesState, SceneKey}, map::RowType, math::V2, ring_buffer::RingBuffer, PlayerInputs, Pos, TICKS_PER_SECOND};
use crossy_multi_core::{GameState, PlayerId};
use crossy_multi_core::player::PlayState;
use crossy_multi_core::map::Map;
use crossy_multi_core::events::Event;
use crate::{audio::{self, g_music_volume}, dan_lerp, entities::{self, create_dust, Entity, EntityContainer, IsEntity, OutfitSwitcher}, lerp_color_rgba, pause::{Pause, PauseResult}, player_local::{PlayerInputController, PlayerLocal, Skin}, sprites, title_screen::{ActorController, TitleScreen}, to_vector2, BLACK, ORANGE, PINK, RED, WHITE, YELLOW};
use froggy_rand::FroggyRand;
use fields_iter::FieldsInspect;
use std::mem::MaybeUninit;
use crate::config_types::ConfigColor;
use crate::game::Game;
use crate::gfx::GfxResources;
use crate::world::SceneState;
use crate::reflection::ReflectionScene;

// Rows beyond the screen that cars and logs are kept for: above, enough for the whole of a road partly on screen
// and its air (road_air.rs: at most 10 rows and 2 of air); below, a couple (and props below that are pruned).
const NEAR_ROWS_ABOVE: i32 = 12;
const NEAR_ROWS_BELOW: i32 = 2;

// How far above the rules' screen the camera can go, in rows (the title screen, the pan down before a round). The
// client reads the map up to NEAR_ROWS_ABOVE (and a road's rows) above the camera, which has to stay within what's
// generated: map::GENERATE_AHEAD_ROWS above the screen.
const CAMERA_MAX_ROWS_ABOVE_SCREEN: i32 = crossy_multi_core::map::GENERATE_AHEAD_ROWS - NEAR_ROWS_ABOVE - 8;

pub struct Client {
    t: i32,
    t_leave_title_screen: Option<i32>,

    pub debug: bool,

    // Disable some gui / teaching elements.
    pub trailer_mode: bool,

    pub exit: bool,
    pub seed: String,

    pub pause: Option<Pause>,

    pub title_screen: Option<TitleScreen>,

    // Long-lived GPU resources (shaders, render targets, textures): survive scene and game changes.
    pub gfx: GfxResources,
    // Persistent UI presentation: transitions, big text, announcements.
    pub ui: UiState,
    // The current game/session: live game source, input bindings, reactions, camera and transition state.
    pub session: SessionState,
    // Scene-lifetime state for the current SceneKey; replaced whole when the key changes.
    pub scene: SceneState,

    actor_controller: ActorController,

    bg_music: TitleBGMusic,

    pub frame_ring_buffer: RingBuffer<Option<Vec<u8>>>,
    pub recording_gif: bool,
    pub recording_gif_name: String,
}

// Persistent presentation state that spans scenes and rounds.
pub struct UiState {
    pub visual_effects: VisualEffects,
    pub big_text_controller: crate::bigtext::BigTextController,
}

// One game/session: persists across rounds/scenes, replaced whole when a new game is installed
// (Client::install_session: a new lobby, going online, a lost session).
pub struct SessionState {
    pub game: Game,
    pub camera: Camera,
    pub player_input_controller: PlayerInputController,
    pub reactions: crate::reactions::Reactions,
    pub prev_rules: Option<CrossyRulesetFST>,
}

impl SessionState {
    pub fn new(game: Game) -> Self {
        // This window's players are its peer's slots (peer 0's in a local game).
        let mut player_input_controller = PlayerInputController::default();
        if let Some(peer) = game.local_peer() {
            player_input_controller.peer = peer;
        }
        Self {
            game,
            camera: Camera::new(),
            player_input_controller,
            reactions: crate::reactions::Reactions::new(),
            prev_rules: None,
        }
    }
}

// The background checkerboard: two alternating colours per row type.
#[derive(Debug, Default, FieldsInspect)]
pub struct RowColorsConfig {
    pub grass_0: ConfigColor,
    pub grass_1: ConfigColor,
    pub river_0: ConfigColor,
    pub river_1: ConfigColor,
    pub road_0: ConfigColor,
    pub road_1: ConfigColor,
    pub icy_0: ConfigColor,
    pub icy_1: ConfigColor,
    pub stage_0: ConfigColor,
    pub stage_1: ConfigColor,

    // Lobby rows above the start fade to lobby_fade_color over this many rows.
    pub lobby_fade_rows: f32,
    pub lobby_fade_color: ConfigColor,
}

pub static mut g_row_colors_config: MaybeUninit<RowColorsConfig> = MaybeUninit::uninit();

// Block/lava stage presentation (style.ini): floor tiles, walls, pushable blocks, bridges and lava. Drawn in code
// so they read differently from the starting gate's block sprite.
#[derive(Debug, Default, FieldsInspect)]
pub struct BlockStageColorsConfig {
    pub no_block_0: ConfigColor,
    pub no_block_1: ConfigColor,
    pub wall_base: ConfigColor,
    pub wall_light: ConfigColor,
    pub wall_dark: ConfigColor,
    pub block_base: ConfigColor,
    pub block_light: ConfigColor,
    pub block_dark: ConfigColor,
    pub bridge_base: ConfigColor,
    pub bridge_light: ConfigColor,
    pub bridge_ember: ConfigColor,
    pub lava_0: ConfigColor,
    pub lava_1: ConfigColor,
    pub lava_glow: ConfigColor,
}

pub static mut g_block_stage_colors_config: MaybeUninit<BlockStageColorsConfig> = MaybeUninit::uninit();

pub fn block_stage_colors_config() -> &'static BlockStageColorsConfig {
    unsafe { g_block_stage_colors_config.assume_init_ref() }
}

// The flies minigame's HUD (ui.ini): its clock, the marker over the prize, and the flies' shadows.
#[derive(Debug, Default, FieldsInspect)]
pub struct FliesHudConfig {
    // The clock: the seconds left, centred at the top of the screen, clock_scale times the small digits, their top at
    // clock_y. In the last clock_warn_seconds it's clock_warn_color; in the last clock_beep_seconds it beeps each
    // second (reactions.rs) and swells by clock_pulse (of its size) on the beep, shrinking back over the second.
    pub clock_scale: f32,
    pub clock_y: f32,
    pub clock_color: ConfigColor,
    pub clock_warn_seconds: u32,
    pub clock_warn_color: ConfigColor,
    pub clock_beep_seconds: u32,
    pub clock_pulse: f32,
    // The marker over the prize: an arrow pointing down at it, its tip marker_gap pixels above the prize, marker_width
    // wide and marker_height tall, outlined; bobbing marker_bob_px up and down, marker_bob_speed radians a tick.
    pub marker_gap: f32,
    pub marker_width: f32,
    pub marker_height: f32,
    pub marker_color: ConfigColor,
    pub marker_outline: ConfigColor,
    pub marker_bob_px: f32,
    pub marker_bob_speed: f32,
    // The flies' shadows on the ground: fly_shadow_y pixels down their tile, black at fly_shadow_opacity.
    pub fly_shadow_y: f32,
    pub fly_shadow_opacity: f32,
    // A tongue going back in (after it catches something, or its hold at full reach) is drawn reeling in this many ticks
    // a tile (the game has it in at once), with a fly on its tip if it caught one.
    pub tongue_retract_ticks_per_tile: f32,
}

pub static mut g_flies_hud_config: MaybeUninit<FliesHudConfig> = MaybeUninit::uninit();

pub fn flies_hud_config() -> &'static FliesHudConfig {
    unsafe { g_flies_hud_config.assume_init_ref() }
}

pub fn row_colors_config() -> &'static RowColorsConfig {
    unsafe { g_row_colors_config.assume_init_ref() }
}

// Road markings, painted on the road's checker: a line along each outer edge of a road, and a dashed line where
// the traffic changes direction.
#[derive(Debug, Default, FieldsInspect)]
pub struct RoadMarkingsConfig {
    pub enabled: bool,
    // edge_px pixels wide, edge_inset_px in from the road's top and bottom edges.
    pub edge_color: ConfigColor,
    pub edge_px: i32,
    pub edge_inset_px: i32,
    // centre_px pixels wide, on the upper of the two rows where the direction changes: dashes centre_dash pixels
    // long with centre_gap pixel gaps.
    pub centre_color: ConfigColor,
    pub centre_px: i32,
    pub centre_dash: i32,
    pub centre_gap: i32,
}

pub static mut g_road_markings_config: MaybeUninit<RoadMarkingsConfig> = MaybeUninit::uninit();

pub fn road_markings_config() -> &'static RoadMarkingsConfig {
    unsafe { g_road_markings_config.assume_init_ref() }
}

#[derive(Debug, Default, FieldsInspect)]
pub struct CameraConfig {
    // Follow smoothing, dan_lerp k (higher is slower).
    pub follow_k: f32,
    // In the lobby k eases back to follow_k with this dan_lerp k (after the title screen sets it high).
    pub lobby_k_ease: f32,
    // While the title screen is up the camera waits above the lobby.
    pub title_y: f32,
    pub title_k: f32,

    // During the round warmup countdown the camera pans down from warmup_pan_rows above the start,
    // easing in over warmup_pan_duration_s, starting warmup_pan_start_s before the countdown ends.
    pub warmup_pan_start_s: f32,
    pub warmup_pan_duration_s: f32,
    pub warmup_pan_rows: f32,

    // Pixels of shake per unit of VisualEffects::screenshake.
    pub screenshake_mult: f32,
}

pub static mut g_camera_config: MaybeUninit<CameraConfig> = MaybeUninit::uninit();

pub fn camera_config() -> &'static CameraConfig {
    unsafe { g_camera_config.assume_init_ref() }
}

#[derive(Debug, Default, FieldsInspect)]
pub struct VisualEffectsConfig {
    pub whiteout_frames: i32,
    // whiteout() scrambles the palette (the glitch pass, see [ScreenShaderConfig]) rather than flashing white.
    // Off by default.
    pub whiteout_palette_swap: bool,
    // Palette remaps rolled per frame after whiteout() (with whiteout_palette_swap), and the fraction kept each tick.
    pub palette_scramble: f32,
    pub palette_scramble_decay: f32,
    // 0..1 strength of the torn bands after screenshake() (0 by default), and the fraction kept each tick.
    pub tear: f32,
    pub tear_decay: f32,
    // Strengths set by screenshake() / noise(), and how fast they decay each tick.
    pub screenshake: f32,
    pub noise: f32,
    pub screenshake_decay: f32,
    pub noise_decay: f32,
    // Gamepad rumble strength and decay per tick.
    pub vibration: f32,
    pub vibration_decay: f32,
}

pub static mut g_visual_effects_config: MaybeUninit<VisualEffectsConfig> = MaybeUninit::uninit();

pub fn visual_effects_config() -> &'static VisualEffectsConfig {
    unsafe { g_visual_effects_config.assume_init_ref() }
}

#[derive(Debug, Default, FieldsInspect)]
pub struct MusicConfig {
    // Low pass cutoff on the title screen, and the cutoff that counts as open.
    pub title_lowpass_hz: f32,
    pub open_lowpass_hz: f32,
    // dan_lerp k towards the cutoff (higher is slower), normally and when leaving the title screen.
    pub lowpass_k: f32,
    pub title_fade_out_lowpass_k: f32,
    // While the menu's open, on all the game's sound and music but not the menu's (audio.rs): the cutoff, and the
    // dan_lerp k towards it and back.
    pub menu_lowpass_hz: f32,
    pub menu_lowpass_k: f32,
    // Crowd volume is 1 / (1 + falloff * pixels the camera is below the start).
    pub crowd_volume_falloff: f32,
}

pub static mut g_music_config: MaybeUninit<MusicConfig> = MaybeUninit::uninit();

pub fn music_config() -> &'static MusicConfig {
    unsafe { g_music_config.assume_init_ref() }
}

impl Client {
    // The game as the client reads it (docs/reactions.md, "The model"); in a local game both are the present.
    // view: where things are and how they move (players, hops, the frame's cars and logs). In a networked game the
    // predicted present, with this window's input at once, held at the committed frame across a round changeover.
    pub fn view(&self) -> &GameState {
        self.session.game.view()
    }

    // committed: outcomes, from the rules state (who's alive, the countdown, the round ending, winners, the screen's
    // scroll). In a networked game the last frame with every input, which won't change.
    pub fn committed(&self) -> &GameState {
        self.session.game.committed()
    }

    // Generated ahead of the present (the predicted present in a networked game), so it has every row either reads.
    pub fn map(&self) -> &Map {
        self.session.game.map()
    }

    // What happened in a frame (core's events.rs), while it's kept: in a local game the present, in a networked one
    // the frames from about the confirmed frame on (a frame's events can change until it's committed).
    pub fn events_at(&self, frame: u32) -> Option<&[Event]> {
        self.session.game.events_at(frame)
    }

    pub fn new(debug: bool, seed: &str) -> Self {
        println!("Initialising, Seed {}", seed);
        let game_config = GameConfig::default();
        //game_config.bypass_lobby = true;
        //game_config.minimum_players = 1;
        let session = SessionState::new(Game::new_local(game_config, seed));
        let scene_key = session.game.committed().rules_state.scene_key();

        let mut actor_controller = ActorController::default();
        actor_controller.spawn_positions_grid.push((V2::new(0.0, 3.0), true));

        Self {
            t: 0,
            t_leave_title_screen: None,
            debug,
            trailer_mode: false,
            seed: seed.to_owned(),
            exit: false,
            pause: None,
            title_screen: Some(TitleScreen::default()),
            gfx: GfxResources::load(),
            ui: UiState {
                visual_effects: VisualEffects::default(),
                big_text_controller: Default::default(),
            },
            session,
            scene: SceneState::new(scene_key),
            actor_controller,
            bg_music: TitleBGMusic::new(),
            frame_ring_buffer: RingBuffer::new_with_value(60 * 60, None),
            recording_gif: false,
            recording_gif_name: String::default(),
        }
    }

    // Every new game comes in here: the session is replaced whole, with the scene for where it starts and the UI's state
    // about the game (announcements, the title's actors) made afresh. Nothing of the last game is left but the seed,
    // and what's the window's own (the title screen, music, transitions).
    fn install_session(&mut self, game: Game) {
        self.session = SessionState::new(game);
        self.scene = SceneState::new(self.session.game.committed().rules_state.scene_key());
        self.ui.big_text_controller = Default::default();
        self.actor_controller.reset();
        self.pause = None;
    }

    // Starts a networked game (--net): every peer's player in the round from the start, this window's driven by
    // its device (or a bot), the others' by their windows.
    pub fn start_net(&mut self, args: &crate::net_game::NetArgs) {
        let map_seed = self.session.game.map().get_seed();
        let net = match crate::net_game::NetGame::start(args, map_seed) {
            Ok(net) => net,
            Err(e) => {
                if crate::console::initialized() {
                    println!("Error: net: {}", e);
                }
                crate::console::err(&format!("net: {}", e));
                return;
            }
        };
        let conditions = net.conditions_text();

        self.install_session(Game::Online(net));
        self.title_screen = None;

        // Players join by pressing (or a bot joins now).
        self.session.player_input_controller.only_device = args.device;
        if args.bot {
            self.session.player_input_controller.add_bot(self.session.game.predicted());
        }

        let link = if args.loopback {
            "the others bots in this process (loopback)".to_owned()
        }
        else {
            format!("listening on {}", args.peers[args.local_peer])
        };
        let lines = vec![
            format!("net: peer {} of {}, {}, map seed {}; {}; players join by pressing{}",
                args.local_peer, args.peers.len(), link, map_seed,
                if args.round { "straight into a round once enough have joined" } else { "in the lobby" },
                match args.device { Some(device) => format!(" ({:?} only)", device), None => String::new() }),
            format!("net: {}. Console: net, net_lag, net_outage, net_bot. F2 status line, F3 lag presets.",
                conditions),
        ];
        for line in lines.iter() {
            if crate::console::initialized() {
                println!("{}", line);
            }
            crate::console::info(line);
        }
    }

    // A new round, lobby or arena: a fresh SceneWorld, with its players' entities from the committed state. Of the old
    // entities only which way they faced comes along. A press buffered on one goes with it on purpose: it was for the
    // round that's over (often from a player who'd died in it), and would hop them as soon as the next one let them.
    fn enter_scene(&mut self, key: SceneKey) {
        let mut facings = Vec::new();
        for player in self.scene.world.entities.players.inner.iter() {
            facings.push((player.player_id, player.x_flip));
        }
        self.scene = SceneState::new(key);
        self.create_player_entities(&facings);
    }

    // Every player in the committed state without an entity gets one (local, another window's, or a bot's), as it should
    // be drawn from this tick on: they may not tick until the next. facings: which way players faced in the scene before
    // (their x_flip), for those whose last hop was up or down. Entities go when their player's gone from the committed
    // state (Client::tick).
    fn create_player_entities(&mut self, facings: &[(PlayerId, bool)]) {
        let online = self.session.game.is_online();
        let committed = self.session.game.committed();
        let map = self.session.game.map();
        for (id, state) in committed.player_states.iter() {
            let mut has_entity = false;
            for player in self.scene.world.entities.players.inner.iter() {
                if player.player_id == id {
                    has_entity = true;
                }
            }
            if has_entity {
                continue;
            }

            let (controller_id, steam_controller_id) = self.session.player_input_controller.controller_ids(id);
            let player = self.scene.world.entities.players.create(Pos::Absolute(V2::default()));
            player.set_from(state, map, committed.frame_id, &committed.rules_state.fst);
            for (facing_id, x_flip) in facings.iter() {
                if *facing_id == id {
                    player.x_flip = *x_flip;
                }
            }
            match state.facing {
                crossy_multi_core::Input::Left => player.x_flip = true,
                crossy_multi_core::Input::Right => player.x_flip = false,
                _ => {}
            }
            // The pad driving it, for rumble.
            player.controller_id = controller_id;
            player.steam_controller_id = steam_controller_id;
            if online {
                player.constant_hops = true;
            }
            // After its skin and facing, which it's placed by.
            if state.bot {
                player.antenna = Some(crate::antenna::Antenna::new(player.antenna_root(), player.x_flip));
            }
        }
    }

    // A networked game whose session is over for this window (the coordinator's gone: there's no host migration; or
    // the coordinator removed this window) falls back to a new local game in the lobby, where its players join again
    // by pressing. True if it did.
    fn leave_lost_session(&mut self) -> bool {
        let Some(net) = self.session.game.net() else {
            return false;
        };
        if !net.peer.session.is_removed() {
            return false;
        }

        crate::console::info("net: the session's over: back to a local lobby");
        self.new_local_game(&crate::shitty_rand_seed(), Some(false));
        true
    }

    // A new local game in the lobby. Not in a networked game: the other windows would wait for this one until it timed
    // out (telling them it's leaving isn't built yet).
    pub fn goto_loby_seed(&mut self, seed: &str, bypass_lobby: Option<bool>) {
        if self.session.game.is_online() {
            crate::console::err("Can't go to a new lobby in a networked game (leaving a session isn't built yet)");
            return;
        }
        self.new_local_game(seed, bypass_lobby);
    }

    // With the config of the game before (min_players, invincible), but for bypass_lobby if given.
    fn new_local_game(&mut self, seed: &str, bypass_lobby: Option<bool>) {
        let mut config = self.session.game.committed().rules_state.config;
        if let Some(bl) = bypass_lobby {
            config.bypass_lobby = bl;
        }
        if !seed.is_empty() {
            self.seed = seed.to_owned();
        }

        self.install_session(Game::new_local(config, &self.seed));

        self.ui.visual_effects.noise();
        self.ui.visual_effects.whiteout();
        self.ui.visual_effects.screenshake();
        audio::play("car");
    }

    pub fn open_menu(&mut self) {
        self.pause = Some(Pause::new(self.session.game.is_online()));
    }

    // Stopped by the menu. Only a local game is: a networked one goes on behind it.
    pub fn is_paused(&self) -> bool {
        self.pause.is_some() && !self.session.game.is_online()
    }

    pub fn tick(&mut self) {
        // As the tick starts: the press that closes the menu isn't the game's.
        let menu_open = self.pause.is_some();
        let paused = self.is_paused();

        self.bg_music.tick();
        audio::tick(menu_open);
        self.ui.visual_effects.tick();

        if let Some(pause) = self.pause.as_mut() {
            match pause.tick(&mut self.ui.visual_effects) {
                PauseResult::Nothing => {},
                PauseResult::Unpause => {
                    self.pause = None;
                },
                PauseResult::Exit => {
                    self.exit = true;
                }
                PauseResult::Lobby => {
                    self.goto_loby_seed(&crate::shitty_rand_seed(), Some(false));
                },
                PauseResult::Feedback => {
                    // @TODO
                    self.pause = None;
                },
            }
        }
        if paused {
            return;
        }

        self.t += 1;

        if let Some(title) = self.title_screen.as_mut() {
            if (title.t - title.goto_next_t.unwrap_or(title.t) > 10) {
                self.bg_music.mode = BGMusicMode::FadingOutLowpass;
            }
            else {
                self.bg_music.mode = BGMusicMode::Lowpassed;
            }

            if !title.tick(&mut self.ui.visual_effects, self.bg_music.current_time_in_secs()) {
                self.title_screen = None;
                self.t_leave_title_screen = Some(self.t);
            }
            else {
                // @Hacky
                let camera_cfg = camera_config();
                let title_y = camera_cfg.title_y.max(-(CAMERA_MAX_ROWS_ABOVE_SCREEN * 8) as f32);
                self.session.camera.k = camera_cfg.title_k;
                self.session.camera.y = title_y;
                self.session.camera.y_mod = title_y;
                self.session.camera.target_y = title_y;
                self.scene.world.entities.tick_visuals();
                return;
            }
        }
        else {
            if let CrossyRulesetFST::Lobby { .. } = &self.committed().rules_state.fst {
                self.bg_music.mode = BGMusicMode::Normal;
            }
            else {
                self.bg_music.mode = BGMusicMode::Paused;
            }
        }

        // Behind the menu a networked game goes on, seen and heard as ever, with this window's players standing still:
        // pausing it would stall every other window.
        let inputs = if menu_open {
            PlayerInputs::default()
        }
        else {
            self.session.player_input_controller.tick(self.session.game.predicted(), self.session.game.map(), &mut self.scene.world.entities.players)
        };
        match &mut self.session.game {
            Game::Online(net) => {
                let _b = crate::timed_block!("NetTick");
                // This window's players whose join was turned away, or who are gone: whatever drove them is free.
                for gone in net.tick(&inputs) {
                    self.session.player_input_controller.remove(*gone);
                }
            }
            Game::Local(timeline) => {
                let _b = crate::timed_block!("LocalTick");
                timeline.tick(inputs);
                // Whatever drove a player that's gone (left, drowned in the lobby, or turned away when full) is free.
                self.session.player_input_controller.unbind_missing(timeline.top_state());
            }
        }
        if self.leave_lost_session() {
            return;
        }
        // Players who joined.
        self.create_player_entities(&[]);

        let transitions = {
            StateTransition::new(&self.committed().rules_state.fst, &self.session.prev_rules)
        };

        let view = self.session.game.view();
        let committed = self.session.game.committed();
        self.session.camera.tick(Some(&committed.rules_state), &self.ui.visual_effects, &transitions);

        let mut to_remove = Vec::new();
        for local_player in self.scene.world.entities.players.inner.iter_mut() {
            if let Some(state) = view.player_states.get(local_player.player_id) {
                // In the round and the skin: the committed state's (an outfit switcher changes the skin: a reaction
                // shows it).
                let mut play = PlayState::Waiting;
                if let Some(committed_state) = committed.player_states.get(local_player.player_id) {
                    play = committed_state.play;
                    if committed_state.skin != local_player.skin.player_skin {
                        local_player.skin = Skin::from_enum(committed_state.skin);
                    }
                }
                local_player.tick(
                    state,
                    play,
                    view,
                    committed,
                    self.session.game.map(),
                    &committed.rules_state.fst,
                    &mut self.scene.world.entities.crowns);
            }
            else if !committed.player_states.contains(local_player.player_id) {
                // Gone from the game (left, or drowned in the lobby: that's a Death, whose reaction shows it).
                to_remove.push((local_player.player_id, local_player.entity_id));
            }
        }

        // Before the players gone are removed: a lobby drowning's reaction reads their entity.
        crate::reactions::react(self);

        for (remove_player_id, remove_entity_id) in to_remove {
            self.session.player_input_controller.remove(remove_player_id);
            self.scene.world.entities.players.delete_entity_id(remove_entity_id);
        }

        // After the reactions, which are to the scene that's ending. The new scene's entities tick from the next frame.
        let scene_key = self.session.game.committed().rules_state.scene_key();
        if self.scene.key != scene_key {
            self.enter_scene(scene_key);
        }

        let view = self.session.game.view();
        let committed = self.session.game.committed();
        let map = self.session.game.map();
        let props_block = crate::timed_block!("Props");
        self.scene.world.prop_controller.tick(
            &committed.rules_state,
            map,
            &mut self.scene.world.entities,
            self.session.camera.y as i32 / 8);

        sync_outfit_switchers(&committed.rules_state.fst, &mut self.scene.world.entities.outfit_switchers);
        if let CrossyRulesetFST::Lobby { .. } = &committed.rules_state.fst {
            let rand = FroggyRand::from_hash((self.session.game.map().get_seed(), committed.rules_state.fst.get_round_id(), committed.rules_state.game_id, self.scene.world.prop_controller.t));

            for switcher in self.scene.world.entities.outfit_switchers.inner.iter() {
                let rand = rand.subrand(switcher.pos);
                let particles = crate::entities::particles_config();
                if (rand.gen_unit(1) < particles.outfit_switcher_dust_chance) {
                    let color = (Skin::from_enum(switcher.skin).color);
                    let dust = create_dust(rand, &mut self.scene.world.entities.dust, particles.outfit_switcher_dust_offset, V2::new(switcher.pos.x as f32 * 8.0 + 4.0, switcher.pos.y as f32 * 8.0 + 4.0), color);
                    _ = dust;
                    //dust.tint = color;
                }
            }
        }

        // Handle crowd sounds.
        match &committed.rules_state.fst {
            CrossyRulesetFST::RoundWarmup(_) | CrossyRulesetFST::Round(_) | CrossyRulesetFST::RoundCooldown(_)
            => {
                let screen_offset = (self.session.camera.y.min(0.0)).abs();
                audio::ensure_playing_with_volume("win", 1.0 / (1.0 + music_config().crowd_volume_falloff * screen_offset));
            },
            _ => {
                audio::stop("win");
            },
        }

        // @TODO how do we model this?
        drop(props_block);

        let obstacles_block = crate::timed_block!("CarsAndLogs");
        // Should cars be ephemeral actors?
        self.scene.world.entities.cars.inner.clear();
        self.scene.world.entities.lillipads.inner.clear();

        //let rows = self.session.game.map().get_row_view(top.get_round_id(), top.rules_state.fst.get_screen_y());
        // Only the roads and rivers on and near the screen: every one generated so far this round would grow without
        // limit as the round goes on (and so would everything that loops over cars and logs).
        let near_rows_min = self.session.camera.y as i32 / 8 - NEAR_ROWS_ABOVE;
        let near_rows_max = self.session.camera.y as i32 / 8 + 20 + NEAR_ROWS_BELOW;
        let cars = self.session.game.map().get_cars_in_rows(view.get_round_id(), view.frame_id, near_rows_min, near_rows_max);
        for placement in cars {
            let car_id = self.scene.world.entities.create_entity(Entity {
                id: 0,
                entity_type: entities::EntityType::Car,
                pos: Pos::Absolute(V2::new(placement.x as f32 * 8.0, placement.y as f32 * 8.0)),
            });
            let car = self.scene.world.entities.cars.get_mut(car_id).unwrap();
            car.flipped = placement.inverted;
        }

        let lillies = self.session.game.map().get_lillipads_in_rows(view.get_round_id(), view.frame_id, near_rows_min, near_rows_max);
        for placement in lillies.iter() {
            self.scene.world.entities.create_entity(Entity {
                id: 0,
                entity_type: entities::EntityType::Lillipad,
                pos: Pos::Absolute(V2::new(placement.x as f32 * 8.0, placement.y as f32 * 8.0)),
            });
        }

        if let CrossyRulesetFST::Lobby { raft_pos, .. } = &committed.rules_state.fst {
            // The raft floats at the water's level, below the far bank's face.
            let pos = V2::new(*raft_pos, 10.0) * 8.0 + V2::new(0.0, self.scene.world.water.wall_px());

            if self.scene.world.entities.raft_sails.inner.is_empty() {
                let raft = self.scene.world.entities.raft_sails.create(Pos::Absolute(pos));
                raft.setup();
            }

            let raft = self.scene.world.entities.raft_sails.inner.first_mut().unwrap();
            raft.tick(pos);
        }
        else {
            self.scene.world.entities.raft_sails.inner.clear();
        }

        drop(obstacles_block);

        {
            let _b = crate::timed_block!("WaterTick");
            self.scene.world.water.tick(self.session.game.map(), view.get_round_id(), &committed.rules_state.fst, self.session.camera.y as i32 / 8, &self.scene.world.entities.players.inner, &lillies);
        }
        {
            let _b = crate::timed_block!("RiverLifeTick");
            self.scene.world.river_life.tick(&mut self.scene.world.water, self.session.game.map(), view.get_round_id());
        }
        {
            let _b = crate::timed_block!("GrassTick");
            self.scene.world.grass.tick(self.session.game.map(), view.get_round_id(), self.session.camera.y as i32 / 8, &self.scene.world.entities.players.inner, &self.scene.world.entities.cars.inner);
        }
        {
            let _b = crate::timed_block!("WearTick");
            self.scene.world.wear.tick(self.session.game.map(), view, self.session.camera.y as i32 / 8, &self.scene.world.entities.players.inner);
        }
        {
            let _b = crate::timed_block!("SnowTick");
            self.scene.world.snow.tick(self.session.game.map(), view.get_round_id(), self.session.camera.y as i32 / 8, &self.scene.world.entities.players.inner);
        }
        {
            let _b = crate::timed_block!("RoadAirTick");
            self.scene.world.road_air.tick(self.session.game.map(), view.get_round_id(), self.session.camera.y as i32 / 8, &self.scene.world.entities.cars.inner, &self.scene.world.entities.players.inner);
        }

        // Players on the water (logs, the raft) sit at its level: wall_px lower, blended across a hop on or off.
        let drop = self.scene.world.water.wall_px();
        for player in self.scene.world.entities.players.inner.iter_mut() {
            let row = player.pos.y.floor();
            let f = player.pos.y - row;
            let here = if self.scene.world.water.is_water_row(row as i32) { 1.0 } else { 0.0 };
            let next = if self.scene.world.water.is_water_row(row as i32 + 1) { 1.0 } else { 0.0 };
            player.water_drop = drop * (here * (1.0 - f) + next * f);
        }

        self.ui.big_text_controller.tick(committed, &self.scene.world.entities.players, self.session.camera.y);

        // The bottom of the screen in world pixels, plus a margin: what's further down can go. (screen_y is in rows.)
        let camera_y_max = ((committed.rules_state.fst.get_screen_y() + 20 + NEAR_ROWS_BELOW) * 8) as f32;
        self.scene.world.entities.bubbles.prune_dead(camera_y_max);
        self.scene.world.entities.props.prune_dead(camera_y_max);
        self.scene.world.entities.dust.prune_dead(camera_y_max);
        self.scene.world.entities.crowns.prune_dead(camera_y_max);
        self.scene.world.entities.snowflakes.prune_dead(camera_y_max);

        self.session.prev_rules = Some(committed.rules_state.fst.clone());

        if let CrossyRulesetFST::Lobby { .. } = &committed.rules_state.fst {
            self.actor_controller.tick(self.bg_music.current_time_in_secs());
        }
        else {
            self.actor_controller.reset();
        }

        // After pruning, so this matches the old order where animation stepped inside draw.
        let _b = crate::timed_block!("TickVisuals");
        self.scene.world.entities.tick_visuals();
    }

    // What's below the river's surface (its checker, the weeds and fish, the underlogs) into the water's underwater
    // target, before the main pass, which draws it through the surface (Water::draw_underwater). Nothing if there's
    // no water on screen.
    pub unsafe fn draw_underwater_prepass(&self) { unsafe {
        let view = self.view();
        let screen_y = self.session.camera.y as i32 / 8;
        if crate::reflection::water_blocks(self.session.game.map(), view.get_round_id(), screen_y).is_empty() {
            return;
        }

        raylib_sys::BeginTextureMode(self.gfx.water.underwater_target());
        raylib_sys::ClearBackground(crate::config_types::TRANSPARENT);
        raylib_sys::BeginMode2D(self.session.camera.to_raylib());

        // The river's checker, as draw_background draws it, water rows only.
        let colors = row_colors_config();
        let rows = self.session.game.map().get_row_view(view.get_round_id(), screen_y);
        for row_with_y in rows {
            if !crate::reflection::is_water(&row_with_y.row.row_type) {
                continue;
            }
            let y = row_with_y.y;
            for x in 0..160 / 8 {
                let col = if (x + y) % 2 == 0 { *colors.river_0 } else { *colors.river_1 };
                raylib_sys::DrawRectangle(x * 8, y * 8, 8, 8, col);
            }
        }

        self.scene.world.river_life.draw_under();

        // Under each floating log, the part of it below the surface: the log's shape, darker, a little lower, so it
        // peeks out under the log's front edge through the water.
        let water_cfg = crate::water::water_config();
        if water_cfg.underlog_opacity > 0.0 {
            let tint = sprites::with_opacity(*water_cfg.underlog_tint, water_cfg.underlog_opacity);
            for log in self.floating_logs(screen_y) {
                sprites::draw_scaled_tinted("log", 0, log.x, log.y + water_cfg.underlog_px, 1.0, tint);
            }
        }

        raylib_sys::EndMode2D();
        raylib_sys::EndTextureMode();
    }}

    // The ground: the checkerboard and row furniture, wear, and the grass behind players. The main pass's first
    // layer, and what the heat haze bends (draw_heat_prepass).
    unsafe fn draw_ground(&self, screen_y: i32) { unsafe {
        let ground = true;
        let edge_cols = 0;
        let mirror = false;
        self.draw_background(screen_y, ground, edge_cols, mirror);
        self.scene.world.wear.draw();
        self.scene.world.grass.draw_back();
    }}

    // The ground into the road air's target, before the main pass, which draws it back bent by the hot air over the
    // roads (RoadAir::draw_haze). Nothing if no road is on screen.
    pub unsafe fn draw_heat_prepass(&self) { unsafe {
        if !self.gfx.road_air.active(&self.scene.world.road_air) {
            return;
        }
        raylib_sys::BeginTextureMode(self.gfx.road_air.ground_target());
        raylib_sys::ClearBackground(BLACK);
        raylib_sys::BeginMode2D(self.session.camera.to_raylib());
        self.draw_ground(self.session.camera.y as i32 / 8);
        raylib_sys::EndMode2D();
        raylib_sys::EndTextureMode();
    }}

    // Things that glow into the bloom light target (bloom.rs), blurred, before the main pass.
    pub unsafe fn draw_bloom_prepass(&self) { unsafe {
        let cfg = crate::bloom::bloom_config();

        raylib_sys::BeginTextureMode(self.gfx.bloom.light_target());
        raylib_sys::ClearBackground(crate::config_types::TRANSPARENT);
        if cfg.enabled {
            let mut camera = self.session.camera.to_raylib();
            camera.zoom = self.gfx.bloom.scale() as f32;
            raylib_sys::BeginMode2D(camera);
            raylib_sys::BeginBlendMode(raylib_sys::BlendMode::BLEND_ADDITIVE as i32);

            if cfg.crown_glow_opacity > 0.0 {
                for crown in self.scene.world.entities.crowns.inner.iter() {
                    crown.draw_glow(cfg.crown_glow_opacity);
                }
            }

            if cfg.prize_glow_opacity > 0.0 {
                let view = self.view();
                if let Some(pos) = flies_prize_pos(&view.rules_state.fst, view.frame_id, self.session.game.map()) {
                    let color = sprites::with_opacity(*cfg.prize_glow_color, cfg.prize_glow_opacity);
                    raylib_sys::DrawCircleV(to_vector2(pos * 8.0 + V2::new(4.0, 4.0)), cfg.prize_glow_radius, color);
                }
            }

            if cfg.antenna_glow_opacity > 0.0 {
                for player in self.scene.world.entities.players.inner.iter() {
                    if let Some(antenna) = player.antenna.as_ref() {
                        if player.is_drawn() {
                            antenna.draw_glow(player.moving, cfg.antenna_glow_opacity);
                        }
                    }
                }
            }

            raylib_sys::EndBlendMode();
            raylib_sys::EndMode2D();
        }
        raylib_sys::EndTextureMode();

        if cfg.enabled {
            self.gfx.bloom.blur();
        }
    }}

    // What the water and the ice reflect, into the reflection target with the camera moved by the margin: the
    // sprites (row furniture with extra rows above to fill the margin, grass, the bank face, actors, entities and
    // particles; no ground, overlays or logs), each upside down about its own base (where it stands), on a
    // transparent background. The water's band and the ice draw it as it is (Reflection::draw_water, draw_ice).
    // None if reflections are off or there's no water or ice on screen.
    pub unsafe fn draw_reflection_prepass(&self) -> Option<ReflectionScene> { unsafe {
        if !crate::reflection::reflection_config().enabled {
            return None;
        }

        let Some((target, margin)) = self.gfx.reflection.target() else {
            return None;
        };

        let view = self.view();
        let screen_y = self.session.camera.y as i32 / 8;
        let water = crate::reflection::water_blocks(self.session.game.map(), view.get_round_id(), screen_y);
        if water.is_empty() && self.ice_tiles(screen_y).is_empty() {
            return None;
        }

        raylib_sys::BeginTextureMode(target);
        raylib_sys::ClearBackground(raylib_sys::Color { r: 0, g: 0, b: 0, a: 0 });

        let mut camera = self.session.camera.to_raylib();
        camera.offset = raylib_sys::Vector2 { x: margin as f32, y: margin as f32 };
        raylib_sys::BeginMode2D(camera);
        // Upside down, triangles face the other way.
        raylib_sys::rlDisableBackfaceCulling();
        self.gfx.reflection.begin_prepass(camera.target.y);

        let extra_rows = (margin + 7) / 8;
        let ground = false;
        let mirror = true;
        self.draw_background(screen_y - extra_rows, ground, extra_rows, mirror);
        self.scene.world.grass.draw_reflected();
        // The far bank's face hangs from the ground down to the water, so upside down about the ground it's above
        // it; the band's shift puts it just below the waterline, between the water and the bank's reflection.
        let water_cfg = crate::water::water_config();
        let wall = self.scene.world.water.wall_px();
        if wall > 0.0 {
            let blocks = crate::reflection::water_blocks(self.session.game.map(), view.get_round_id(), screen_y - extra_rows);
            for block in blocks.iter() {
                raylib_sys::DrawRectangle(-64, (block.top - wall) as i32, 320, wall as i32, *water_cfg.bank_wall_color);
            }
        }
        self.actor_controller.draw_reflected();

        let mut all_entities = Vec::new();
        self.scene.world.entities.extend_all_depth(&mut all_entities);
        all_entities.sort_by_key(|(_, depth)| *depth);
        for (e, _) in all_entities {
            if let Some(base) = self.reflection_base(&e) {
                crate::reflection::begin_mirror(base);
                self.scene.world.entities.draw_entity(e);
                crate::reflection::end_mirror();
            }
        }

        // The flies arena's bunting hangs over its river's bank: upside down about the bank (the river's top), as row
        // furniture is.
        let bunting_y = entities::props_config().bunting_y;
        for block in water.iter() {
            if block.top >= bunting_y {
                crate::reflection::begin_mirror(block.top);
                self.draw_arena_bunting();
                crate::reflection::end_mirror();
                break;
            }
        }

        // Culling applies when the batch is drawn, so draw it before turning culling back on.
        self.gfx.reflection.end_prepass();
        raylib_sys::rlEnableBackfaceCulling();
        raylib_sys::EndMode2D();
        raylib_sys::EndTextureMode();

        Some(ReflectionScene { texture: target.texture, margin: margin as f32 })
    }}

    // The flies minigame (core's flies.rs), in the world under the players: each toad's tongue (out to the tiles it
    // covers, or holding whatever's yanking them), the flies (gliding as they step, buzzing about) and the prize (on a
    // leash in its holder's colour). From the view: where things are.
    fn draw_flies_world(&self) {
        use crossy_multi_core::flies;
        let view = self.view();
        // In the countdown: only the prize, waiting in the middle.
        if let CrossyRulesetFST::FliesWarmup(_) = &view.rules_state.fst {
            if let Some(pos) = flies_prize_pos(&view.rules_state.fst, view.frame_id, self.session.game.map()) {
                draw_fly(pos, self.t, true);
            }
            return;
        }
        let CrossyRulesetFST::Flies(state) = &view.rules_state.fst else {
            return;
        };
        let map = self.session.game.map();
        for (id, player) in view.player_states.iter() {
            if player.play != PlayState::Playing {
                continue;
            }
            let Some(mouth) = self.flies_mouth(id) else {
                continue;
            };
            let mut yank = None;
            if let crossy_multi_core::player::MinigameState::Flies(flies_player) = &player.minigame {
                yank = flies_player.yank;
            }
            match yank {
                Some(yank) => match yank.by {
                    // Yanked by a wall: their tongue's on it.
                    None => draw_tongue(mouth, tile_centre(yank.anchor)),
                    // By a toad: that toad's tongue's on them.
                    Some(by) => {
                        if let Some(by_mouth) = self.flies_mouth(by) {
                            draw_tongue(by_mouth, mouth);
                        }
                    }
                },
                None => {
                    // Reeling in (drawn under what's out now: after a miss it grows again while this goes in).
                    if let Some((tip, fly)) = retracting_tongue_tip(player, mouth, view.frame_id) {
                        draw_tongue(mouth, tip);
                        if fly {
                            draw_fly((tip - V2::new(4.0, 4.0)) * 0.125, self.t + id.0 as i32 * 7, false);
                        }
                    }
                    if let Some(tip) = tongue_tip(player, mouth, view.frame_id, state, &view.player_states, map) {
                        draw_tongue(mouth, tip);
                    }
                }
            }
        }

        for slot in 0..flies::MAX_FLIES {
            let Some(fly) = state.flies[slot] else {
                continue;
            };
            let t = fly.step_t(view.frame_id);
            let from = V2::new(fly.pos.x as f32, fly.pos.y as f32);
            let to = V2::new(fly.to.x as f32, fly.to.y as f32);
            draw_fly(from + (to - from) * t, self.t + slot as i32 * 13, false);
        }

        let prize = &state.golden_fly;
        let Some(pos) = flies_prize_pos(&view.rules_state.fst, view.frame_id, self.session.game.map()) else {
            return;
        };
        if let Some(holder) = prize.holder {
            if let (Some(mouth), Some(player)) = (self.flies_mouth(holder), view.get_player(holder)) {
                unsafe {
                    raylib_sys::DrawLineV(to_vector2(mouth + V2::new(0.0, 2.0)), to_vector2(pos * 8.0 + V2::new(4.0, 4.0)), Skin::from_enum(player.skin).color);
                }
            }
        }
        draw_fly(pos, self.t, true);
    }

    // The flies arena's bunting (PropsConfig): two strings across the bottom, over the river's bank, flags swinging.
    // Over the ground and the water, under the entities, and into the reflection prepass (the river reflects it); in
    // every flies phase.
    fn draw_arena_bunting(&self) {
        let fst = &self.view().rules_state.fst;
        if !matches!(fst, CrossyRulesetFST::FliesWarmup(_) | CrossyRulesetFST::Flies(_) | CrossyRulesetFST::FliesEnd(_)) {
            return;
        }
        let cfg = entities::props_config();
        let colors = [*cfg.bunting_0, *cfg.bunting_1, *cfg.bunting_2, *cfg.bunting_3];
        let spacing = cfg.bunting_spacing.max(1.0);
        // Left string from the screen's edge in, then the right from the middle out.
        for (from, to) in [(0.0, 80.0 - cfg.bunting_inner_x), (80.0 + cfg.bunting_inner_x, 160.0)] {
            let span = to - from;
            if span <= 0.0 {
                continue;
            }
            let height = |x: f32| -> f32 {
                let u = (x - from) / span * 2.0 - 1.0;
                cfg.bunting_y + cfg.bunting_sag * (1.0 - u * u)
            };
            unsafe {
                let mut x = from;
                while x < to {
                    let next = (x + 2.0).min(to);
                    raylib_sys::DrawLineV(to_vector2(V2::new(x, height(x))), to_vector2(V2::new(next, height(next))), *cfg.bunting_string);
                    x = next;
                }
                let flags = (span / spacing).floor() as i32;
                for i in 0..flags {
                    let x = from + (i as f32 + 0.5) * spacing;
                    let y = height(x);
                    let sway = (self.t as f32 * cfg.bunting_sway_speed - x * 0.15).sin() * cfg.bunting_sway_px;
                    let half = cfg.bunting_flag_w * 0.5;
                    let left = V2::new(x - half, y);
                    let right = V2::new(x + half, y);
                    let tip = V2::new(x + sway, y + cfg.bunting_flag_h);
                    let color = colors[(i as usize + if from > 80.0 { 2 } else { 0 }) % colors.len()];
                    raylib_sys::DrawTriangle(to_vector2(left), to_vector2(tip), to_vector2(right), color);
                }
            }
        }
    }

    // The flies minigame's marker over the prize: an arrow bobbing above it, pointing down at it, from the countdown on
    // (where everyone's going). Over the entities. From the view.
    fn draw_prize_marker(&self) {
        let view = self.view();
        let Some(pos) = flies_prize_pos(&view.rules_state.fst, view.frame_id, self.session.game.map()) else {
            return;
        };
        let cfg = flies_hud_config();
        let bob = (self.t as f32 * cfg.marker_bob_speed).sin() * cfg.marker_bob_px;
        let centre = pos * 8.0 + V2::new(4.0, 3.0);
        let tip = V2::new(centre.x.round(), (centre.y - cfg.marker_gap + bob).round());
        let half = cfg.marker_width * 0.5;
        let left = tip + V2::new(-half, -cfg.marker_height);
        let right = tip + V2::new(half, -cfg.marker_height);
        unsafe {
            // Outlined: the same triangle a pixel bigger behind it.
            let outline_tip = tip + V2::new(0.0, 1.5);
            let outline_left = left + V2::new(-1.5, -1.0);
            let outline_right = right + V2::new(1.5, -1.0);
            raylib_sys::DrawTriangle(to_vector2(outline_left), to_vector2(outline_tip), to_vector2(outline_right), *cfg.marker_outline);
            raylib_sys::DrawTriangle(to_vector2(left), to_vector2(tip), to_vector2(right), *cfg.marker_color);
        }
    }

    // Where a toad's tongue comes from: the middle of their sprite.
    fn flies_mouth(&self, id: crossy_multi_core::PlayerId) -> Option<V2> {
        for local in self.scene.world.entities.players.inner.iter() {
            if local.player_id == id {
                return Some(local.pos * 8.0 + V2::new(4.0, 4.0));
            }
        }
        None
    }

    // The flies minigame's clock, and OVERTIME. Outcomes, from the committed frame.
    fn draw_flies_hud(&self) {
        let committed = self.committed();
        let fst = &committed.rules_state.fst;
        let in_flies = matches!(fst, CrossyRulesetFST::FliesWarmup(_) | CrossyRulesetFST::Flies(_) | CrossyRulesetFST::FliesEnd(_));
        if !in_flies {
            return;
        }

        let cfg = flies_hud_config();
        match fst {
            CrossyRulesetFST::Flies(state) => {
                if state.overtime {
                    crate::wobble_font::FONT_SMALL.draw_centered("OVERTIME", 80.0, cfg.clock_y + 9.0, self.t);
                }
                else {
                    draw_flies_clock(state.remaining_ticks);
                }
            }
            // The whole game's time, till it starts.
            CrossyRulesetFST::FliesWarmup(_) => draw_flies_clock(crossy_multi_core::flies::flies_config().game_ticks),
            _ => {}
        }
    }

    // In a networked game: that it's waiting for a peer, or that one's gone (NetGame::screen_message), in small
    // wobbling letters above the middle of the screen (clear of the countdown's numbers, which are in the middle).
    fn draw_net_message(&self) {
        let Some(net) = self.session.game.net() else {
            return;
        };
        let Some(message) = net.screen_message() else {
            return;
        };
        let text = match message {
            crate::net_game::NetMessage::Waiting => "WAITING
FOR A PEER",
            crate::net_game::NetMessage::Disconnected => "PEER
DISCONNECTED",
        };
        crate::wobble_font::FONT_SMALL.draw_centered(text, 80.0, 36.0, self.t);
    }

    // Where an entity meets the ground (world y), to reflect it about: the bottom of its tile, or a player's feet.
    // For something on the water (a player on a log) it's where they'd stand on land: the water's band shifts every
    // reflection down by twice the land's height above the water, and their sprite is already drawn that much lower,
    // so it comes out about their feet. None for what lies flat and doesn't reflect: logs, and ground decoration
    // (props drawn under everything, like foliage).
    fn reflection_base(&self, e: &Entity) -> Option<f32> {
        match e.entity_type {
            entities::EntityType::Lillipad => None,
            entities::EntityType::Prop => {
                let prop = self.scene.world.entities.props.get(e.id)?;
                if let Some(dynamic_depth) = prop.dynamic_depth {
                    if dynamic_depth < 0.0 {
                        return None;
                    }
                }
                Some((prop.pos.y * 8 + 8) as f32)
            }
            entities::EntityType::Player => {
                let player = self.scene.world.entities.players.get(e.id)?;
                Some(player.pos.y * 8.0 + 6.0)
            }
            // Drawn 2 pixels up from their position, like players.
            entities::EntityType::Spectator => Some(e.pos.get_abs().y + 6.0),
            // The mast's foot.
            entities::EntityType::RaftSail => Some(e.pos.get_abs().y + 32.0),
            _ => match e.pos {
                Pos::Coord(c) => Some((c.y * 8 + 8) as f32),
                Pos::Absolute(p) => Some(p.y + 8.0),
                _ => None,
            },
        }
    }

    // Every ice tile on screen (not the blocks on icy rows), as (x, row).
    fn ice_tiles(&self, screen_y: i32) -> Vec<(i32, i32)> {
        let rows = self.session.game.map().get_row_view(self.view().get_round_id(), screen_y);
        let mut tiles = Vec::new();
        for row_with_y in rows {
            if let RowType::IcyRow(state) = &row_with_y.row.row_type {
                for x in 0..20 {
                    let block = x <= state.path_descr.wall_width || x >= 19 - state.path_descr.wall_width || state.blocks.get(x as i32);
                    if !block {
                        tiles.push((x as i32, row_with_y.y));
                    }
                }
            }
        }
        tiles
    }

    // Background rows from screen_y down: the checkerboard ground (if ground) and row furniture (trees,
    // blocks, the barrier). edge_cols extends the walls at the screen edges that many tiles past each side,
    // for the reflection prepass's margin, so the rippled reflection reaches the edge of the screen.
    // With mirror (the reflection prepass), each row's furniture is drawn upside down about the row's bottom.
    unsafe fn draw_background(&self, screen_y: i32, ground: bool, edge_cols: i32, mirror: bool) { unsafe {
        let round_id = self.view().get_round_id();
        let committed = self.committed();
        let rows = self.session.game.map().get_row_view(round_id, screen_y);

        for row_with_y in rows {
            let row = row_with_y.row;
            let y = row_with_y.y;
            if mirror {
                crate::reflection::begin_mirror((y * 8 + 8) as f32);
            }

            let colors = row_colors_config();
            let (col_0, col_1) = match row.row_type {
                RowType::River(_) | RowType::LobbyRiver => {
                    (*colors.river_0, *colors.river_1)
                },
                RowType::Road(_) => {
                    (*colors.road_0, *colors.road_1)
                },
                RowType::IcyRow{..} => {
                    (*colors.icy_0, *colors.icy_1)
                },
                RowType::BlockStage(_) => {
                    (*colors.stage_0, *colors.stage_1)
                },
                RowType::Lobby => {
                    let t = if y > 0 {
                        //println!("y = {} t = 0", y);
                        0.0
                    }
                    else {
                        let yy = -y as f32;
                        let t = (yy as f32 / colors.lobby_fade_rows).clamp(0.0, 1.0);
                        //println!("y = {} yy = {} t = {}", y, yy, t);
                        t
                    };

                    //let t = (-(y as f32).min(0.0) / 10.0).clamp(0.0, 1.0);
                    let fade = *colors.lobby_fade_color;
                    (lerp_color_rgba(*colors.grass_0, fade, t), lerp_color_rgba(*colors.grass_1, fade, t))
                }
                _ => {
                    (*colors.grass_0, *colors.grass_1)
                },
            };

            if ground {
                for x in (0..160 / 8) {
                    let col = if (x + y) % 2 == 0 {
                        col_0
                    }
                    else {
                        col_1
                    };

                    raylib_sys::DrawRectangle(x * 8, y * 8, 8, 8, col);
                }

                if let RowType::BlockStage(descr) = &row.row_type {
                    use crossy_multi_core::map::block_stage::BlockStageCell;
                    let stage_colors = block_stage_colors_config();
                    let px_y = y * 8;
                    for x in 0..20 {
                        let px = x * 8;
                        match descr.cells.cell(x) {
                            BlockStageCell::Wall => {
                                draw_stage_wall(px, px_y, stage_colors);
                            }
                            BlockStageCell::NoBlock => {
                                let base = if (x + y) % 2 == 0 { *stage_colors.no_block_0 } else { *stage_colors.no_block_1 };
                                raylib_sys::DrawRectangle(px, px_y, 8, 8, base);
                            }
                            BlockStageCell::Lava => {
                                raylib_sys::DrawRectangle(px, px_y, 8, 8, *stage_colors.lava_0);
                                if (x + y) % 2 == 0 {
                                    raylib_sys::DrawRectangle(px, px_y, 4, 4, *stage_colors.lava_1);
                                    raylib_sys::DrawRectangle(px + 4, px_y + 4, 4, 4, *stage_colors.lava_1);
                                }
                                else {
                                    raylib_sys::DrawRectangle(px + 4, px_y, 4, 4, *stage_colors.lava_1);
                                    raylib_sys::DrawRectangle(px, px_y + 4, 4, 4, *stage_colors.lava_1);
                                }
                                let bubble_x = px + 1 + ((self.t / 7 + x * 3 + y) % 6);
                                let bubble_y = px_y + 1 + ((self.t / 11 + x + y * 3) % 6);
                                raylib_sys::DrawRectangle(bubble_x, bubble_y, 2, 2, *stage_colors.lava_glow);
                            }
                            BlockStageCell::Floor => {},
                        }
                    }
                }

                if let RowType::Road(descr) = &row.row_type {
                    self.draw_road_markings(round_id, y, descr.inverted);
                }
            }

            if let RowType::Bushes(bush_descr) = &row.row_type {
                for i in 0..=bush_descr.path_descr.wall_width {
                    sprites::draw("tree_top", 1, i as f32 * 8.0, y as f32 * 8.0);
                    sprites::draw("tree_top", 1, (19 - i) as f32 * 8.0, y as f32 * 8.0);
                }
                //let hydrated = bush_descr.hydrate();
            }

            if let RowType::LobbyRiverBankLower = &row.row_type {
                for i in 0..20 {
                    sprites::draw("tree_top", 1, i as f32 * 8.0, y as f32 * 8.0);
                }
            }

            // The flies arena: trees on its walls next to the room, and its pillars.
            if let RowType::Arena { blocks } = &row.row_type {
                for x in 0..20 {
                    if blocks & (1 << x) != 0 && entities::arena_next_to_room(self.session.game.map(), x, y) {
                        sprites::draw("tree_top", 1, x as f32 * 8.0, y as f32 * 8.0);
                    }
                }
            }

            if let RowType::LobbyMain = &row.row_type {
                let i = 1;
                sprites::draw("tree_top", 1, i as f32 * 8.0, y as f32 * 8.0);
                let i = 18;
                sprites::draw("tree_top", 1, i as f32 * 8.0, y as f32 * 8.0);
            }

            if let RowType::IcyRow(state) = &row.row_type {
                //for i in 0..=state.path_descr.wall_width {
                //    sprites::draw("tree_top", 1, i as f32 * 8.0, y as f32 * 8.0);
                //    sprites::draw("tree_top", 1, (19 - i) as f32 * 8.0, y as f32 * 8.0);
                //}

                for x in 0..20 {
                    if x <= state.path_descr.wall_width || x >= 19 - state.path_descr.wall_width || state.blocks.get(x as i32) {
                        sprites::draw("tree_top", 1, x as f32 * 8.0, y as f32 * 8.0);
                    }
                }
                //for block in hydrated.blocks {
                //    sprites::draw("tree_top", 1, block as f32 * 8.0, y as f32 * 8.0);
                //}
                //for ice in hydrated.ice {
                //    sprites::draw("tree_top", 0, ice as f32 * 8.0, y as f32 * 8.0);
                //}
            }

            if let RowType::Path { wall_width } = row.row_type {
                for i in 0..=wall_width {
                    sprites::draw("tree_top", 1, i as f32 * 8.0, y as f32 * 8.0);
                    sprites::draw("tree_top", 1, (19 - i) as f32 * 8.0, y as f32 * 8.0);
                }
            }

            if let RowType::Stands = row.row_type {
                sprites::draw("block", 0, 6.0 * 8.0, y as f32 * 8.0);
                sprites::draw("block", 0, (19.0 - 6.0) * 8.0, y as f32 * 8.0);
            }

            // Walls carry on past the screen edges.
            let edge_sprite = match &row.row_type {
                RowType::Bushes(_) | RowType::Path { .. } | RowType::IcyRow(_) | RowType::LobbyRiverBankLower => Some(("tree_top", 1)),
                RowType::StartingBarrier => Some(("block", 0)),
                _ => None,
            };
            if let Some((sprite, image_index)) = edge_sprite {
                for i in 1..=edge_cols {
                    sprites::draw(sprite, image_index, -i as f32 * 8.0, y as f32 * 8.0);
                    sprites::draw(sprite, image_index, (19 + i) as f32 * 8.0, y as f32 * 8.0);
                }
            }

            if let RowType::StartingBarrier = row.row_type {
                for i in 0..=6 {
                    sprites::draw("block", 0, i as f32 * 8.0, y as f32 * 8.0);
                    sprites::draw("block", 0, (19.0 - i as f32) * 8.0, y as f32 * 8.0);
                }

                if let CrossyRulesetFST::RoundWarmup(_) = &committed.rules_state.fst {
                    for i in 7..(20-7) {
                        sprites::draw("barrier", 0, i as f32 * 8.0, y as f32 * 8.0);
                    }
                }
            }

            if mirror {
                crate::reflection::end_mirror();
            }
        }
    }}

    // A road row's markings (RoadMarkingsConfig): the edge line where the row above or below isn't road, and the
    // dashed centre line where the row below goes the other way. inverted is the row's direction.
    unsafe fn draw_road_markings(&self, round_id: u8, y: i32, inverted: bool) { unsafe {
        let cfg = road_markings_config();
        if !cfg.enabled {
            return;
        }
        let above = road_direction(self.session.game.map(), round_id, y - 1);
        let below = road_direction(self.session.game.map(), round_id, y + 1);
        let top = y * 8;
        let bottom = top + 8;

        let inset = cfg.edge_inset_px.max(0);
        if above.is_none() && cfg.edge_px > 0 {
            raylib_sys::DrawRectangle(0, top + inset, 160, cfg.edge_px, *cfg.edge_color);
        }
        if below.is_none() && cfg.edge_px > 0 {
            raylib_sys::DrawRectangle(0, bottom - inset - cfg.edge_px, 160, cfg.edge_px, *cfg.edge_color);
        }

        if let Some(below_inverted) = below {
            if below_inverted != inverted && cfg.centre_px > 0 && cfg.centre_dash > 0 {
                let period = cfg.centre_dash + cfg.centre_gap.max(0);
                // A gap's half at the left edge, so the dashes sit evenly across the screen.
                let mut x = cfg.centre_gap.max(0) / 2;
                while x < 160 {
                    raylib_sys::DrawRectangle(x, bottom - cfg.centre_px, cfg.centre_dash, cfg.centre_px, *cfg.centre_color);
                    x += period;
                }
            }
        }
    }}

    // Every floating log tile (logs and the lobby raft's): the top left of its row position, in world pixels.
    // Drawn Water::wall_px lower.
    fn floating_logs(&self, screen_y: i32) -> Vec<V2> {
        let mut logs = Vec::new();
        for log in self.scene.world.entities.lillipads.inner.iter() {
            logs.push(log.pos);
        }
        let committed = self.committed();
        if let CrossyRulesetFST::Lobby { raft_pos, .. } = &committed.rules_state.fst {
            let rows = self.session.game.map().get_row_view(self.view().get_round_id(), screen_y);
            for row_with_y in rows {
                if let RowType::LobbyRiver = &row_with_y.row.row_type {
                    for i in 0..4 {
                        logs.push(V2::new((*raft_pos + i as f32) * 8.0, row_with_y.y as f32 * 8.0));
                    }
                }
            }
        }
        logs
    }

    // What floats: the logs and the lobby raft's logs, at the water's level (Water::wall_px below their rows, under
    // the far bank's face), clipped to the water's surface so the near bank hides what's below its edge.
    // The far bank's shadow then falls over them (and the water) under its face. Main pass only.
    unsafe fn draw_floating(&self, screen_y: i32) { unsafe {
        let blocks = crate::reflection::water_blocks(self.session.game.map(), self.view().get_round_id(), screen_y);
        if blocks.is_empty() {
            return;
        }
        let surface = self.scene.world.water.surface_blocks(&blocks);
        let drop = self.scene.world.water.wall_px();
        let camera_y = self.session.camera.to_raylib().target.y;
        let logs = self.floating_logs(screen_y);
        let water_cfg = crate::water::water_config();

        for block in surface.iter() {
            let clip_top = (block.top - camera_y).floor() as i32;
            raylib_sys::BeginScissorMode(0, clip_top, 4096, block.height as i32);

            for log in logs.iter() {
                sprites::draw("log", 0, log.x, log.y + drop);
            }

            if water_cfg.bank_shadow_px > 0.0 {
                let rows = water_cfg.bank_shadow_px.ceil() as i32;
                for i in 0..rows {
                    let strength = water_cfg.bank_shadow_opacity * (1.0 - i as f32 / water_cfg.bank_shadow_px);
                    let col = sprites::with_opacity(*water_cfg.bank_shadow_color, strength.max(0.0));
                    raylib_sys::DrawRectangle(-64, block.top as i32 + i, 320, 1, col);
                }
            }

            raylib_sys::EndScissorMode();
        }
    }}

    // Pushable blocks and lava bridges (core's blocks.rs), from the view: styled tiles sliding between tiles while
    // moving. No client state.
    unsafe fn draw_blocks(&self) { unsafe {
        use crossy_multi_core::blocks::{BlockMoveState, BLOCK_PUSH_TICKS};
        let cfg = block_stage_colors_config();
        let view = self.view();
        for region in view.blocks.regions.iter() {
            let Some(region) = region else {
                continue;
            };
            for slot in 0..region.block_count as usize {
                let block = region.blocks[slot];
                if let BlockMoveState::Bridge = block.move_state {
                    let px = block.pos.x * 8;
                    let py = block.pos.y * 8;
                    draw_stage_bridge(px, py, cfg);
                    continue;
                }
                let mut x = block.pos.x as f32;
                let mut y = block.pos.y as f32;
                if let BlockMoveState::Moving { remaining_ticks, target } = block.move_state {
                    let t = 1.0 - (remaining_ticks.min(BLOCK_PUSH_TICKS) as f32 / BLOCK_PUSH_TICKS as f32);
                    x += (target.x - block.pos.x) as f32 * t;
                    y += (target.y - block.pos.y) as f32 * t;
                }
                draw_stage_block((x * 8.0).round() as i32, (y * 8.0).round() as i32, cfg);
            }
        }
    }}

    // Entities in depth order, with the grass in front of players (GrassField::front_depths) among them. With
    // occlude (main pass), a player on a river's bottom row is clipped at the river's bottom edge, so the near bank
    // hides what of them reaches past it (their shadow, their feet if the drop is big), as it hides the bottom of the
    // logs.
    unsafe fn draw_entities(&self, occlude: bool) {
        // @Perf keep some list and insertion sort
        let mut all_entities = Vec::new();
        self.scene.world.entities.extend_all_depth(&mut all_entities);

        all_entities.sort_by_key(|(_, depth)| *depth);

        let grass_fronts = self.scene.world.grass.front_depths();
        let mut next_grass = 0;

        for (e, depth) in all_entities {
            while next_grass < grass_fronts.len() && grass_fronts[next_grass].0 < depth {
                self.scene.world.grass.draw_front(grass_fronts[next_grass].1);
                next_grass += 1;
            }

            // Logs float; draw_floating draws them, at the water's level.
            if e.entity_type == entities::EntityType::Lillipad {
                continue;
            }

            let mut clip_bottom = None;
            if occlude && e.entity_type == entities::EntityType::Player {
                if let Some(player) = self.scene.world.entities.players.get(e.id) {
                    clip_bottom = self.near_bank_clip(player);
                }
            }

            if let Some(bottom) = clip_bottom {
                unsafe { raylib_sys::BeginScissorMode(0, 0, 4096, bottom); }
                self.scene.world.entities.draw_entity(e);
                unsafe { raylib_sys::EndScissorMode(); }
            }
            else {
                self.scene.world.entities.draw_entity(e);
            }
        }

        while next_grass < grass_fronts.len() {
            self.scene.world.grass.draw_front(grass_fronts[next_grass].1);
            next_grass += 1;
        }
    }

    // For a player on a river's bottom row: the screen y of the river's bottom edge (the near bank's top), to clip
    // them at. None for anyone else.
    fn near_bank_clip(&self, player: &PlayerLocal) -> Option<i32> {
        if player.water_drop <= 0.0 || !player.is_drawn() {
            return None;
        }
        let row = player.pos.y.round() as i32;
        if !self.scene.world.water.is_water_row(row) || self.scene.world.water.is_water_row(row + 1) {
            return None;
        }

        let camera = self.session.camera.to_raylib();
        let bank_top = ((row + 1) * 8) as f32;
        Some(((bank_top - camera.target.y).floor() as i32).max(0))
    }

    // Players behind the lobby raft's sail show as an outline drawn over it. Not in the reflection prepass.
    // @Incomplete the whole outline draws when the player's sprite overlaps the sail's bounding box, so
    // a player beside the sail's slanted edge gets an outline over the ground too.
    // Debug view (set bot_debug): each bot's plan from now on, a line through where it expects to stand in its colour,
    // and a mark where the plan ends: green a goal, yellow the best it could find in its budget, red no moves.
    unsafe fn draw_bot_plans(&self) { unsafe {
        let view = self.view();
        let committed = self.committed();
        for bot in self.session.player_input_controller.bots() {
            let mut color = WHITE;
            for player in self.scene.world.entities.players.inner.iter() {
                if player.player_id == bot.player_id {
                    color = player.skin.color;
                }
            }

            let mut prev: Option<raylib_sys::Vector2> = None;
            for step in bot.plan() {
                let frame = bot.plan_frame_id().wrapping_add(step.t as u32);
                if frame < view.frame_id {
                    continue;
                }
                let point = match step.expected.pos {
                    Pos::Coord(coord) => raylib_sys::Vector2 { x: coord.x as f32 * 8.0 + 4.0, y: coord.y as f32 * 8.0 + 4.0 },
                    Pos::Lillipad(lillipad) => {
                        let x = self.session.game.map().get_lillipad_screen_x(frame, &lillipad, &committed.rules_state.fst);
                        raylib_sys::Vector2 { x: x as f32 * 8.0 + 4.0, y: lillipad.y as f32 * 8.0 + 4.0 }
                    }
                    Pos::Absolute(_) => continue,
                };
                if let Some(prev) = prev {
                    raylib_sys::DrawLineV(prev, point, color);
                }
                prev = Some(point);
            }

            if let Some(end) = prev {
                let mark = match bot.last_search.outcome {
                    crossy_multi_core::bot::ThinkOutcome::Goal => raylib_sys::Color { r: 0, g: 228, b: 54, a: 255 },
                    crossy_multi_core::bot::ThinkOutcome::Best => raylib_sys::Color { r: 255, g: 236, b: 39, a: 255 },
                    crossy_multi_core::bot::ThinkOutcome::NoMoves => raylib_sys::Color { r: 255, g: 0, b: 77, a: 255 },
                    _ => WHITE,
                };
                raylib_sys::DrawRectangle(end.x as i32 - 1, end.y as i32 - 1, 3, 3, mark);
            }
        }
    }}

    unsafe fn draw_sail_cutouts(&self) {
        let cfg = sprites::outline_config();
        if !cfg.sail_cutout {
            return;
        }

        let Some(sail) = self.scene.world.entities.raft_sails.inner.first() else {
            return;
        };

        let col = sprites::with_opacity(*cfg.sail_cutout_color, cfg.sail_cutout_opacity);
        let (sail_min, sail_max) = sail.sail_bounds();
        let sail_depth = sail.get_depth();
        for player in self.scene.world.entities.players.inner.iter() {
            if !player.is_drawn() {
                continue;
            }

            // Drawn before the sail: players come first in entity order, so a tie goes behind.
            if player.get_depth() > sail_depth {
                continue;
            }

            let (p, size) = player.sprite_rect();
            let overlaps = p.x < sail_max.x && p.x + size.x > sail_min.x && p.y < sail_max.y && p.y + size.y > sail_min.y;
            if overlaps {
                player.draw_outline(col);
            }
        }
    }

    // The world and overlays, into the bound framebuffer. reflection is this frame's prepass, if any.
    // Must not change state, so a frame can be drawn more than once (the reflection prepass draws it too).
    pub unsafe fn draw(&self, reflection: Option<ReflectionScene>) { unsafe {
        let view = self.view();
        let committed = self.committed();

        raylib_sys::BeginMode2D(self.session.camera.to_raylib());

        //const bg_fill_col: raylib_sys::Color = hex_color("3c285d".as_bytes());
        raylib_sys::ClearBackground(BLACK);

        let screen_y = self.session.camera.y as i32 / 8;
        let ground_block = crate::timed_block!("DrawGround");
        self.draw_ground(screen_y);
        drop(ground_block);
        // The ground over the roads, bent by the hot air; before the water, which it mustn't draw over.
        let camera = self.session.camera.to_raylib();
        let camera_target = V2::new(camera.target.x, camera.target.y);
        self.gfx.road_air.draw_haze(&self.scene.world.road_air, camera_target, self.ui.visual_effects.t as f32);
        if let Some(scene) = reflection {
            self.gfx.reflection.draw_ice(&self.ice_tiles(screen_y), scene, self.ui.visual_effects.t as f32);
        }
        // Snow over the ice and its reflections, swept away where players have been.
        self.gfx.snow.draw(&self.scene.world.snow, camera_target);

        let blocks = crate::reflection::water_blocks(self.session.game.map(), view.get_round_id(), screen_y);
        if !blocks.is_empty() {
            self.gfx.water.upload(&self.scene.world.water);
        }
        // The far bank's face and what's under the water over the whole river; the reflection band and the surface
        // from the waterline, below the face.
        self.gfx.water.draw_underwater(&self.scene.world.water, &blocks, self.ui.visual_effects.t as f32);
        let surface_blocks = self.scene.world.water.surface_blocks(&blocks);
        if let Some(scene) = reflection {
            let camera = self.session.camera.to_raylib();
            let ripples = self.gfx.water.ripples(&self.scene.world.water, V2::new(camera.target.x, camera.target.y));
            self.gfx.reflection.draw_water(&surface_blocks, self.scene.world.water.wall_px(), scene, ripples, self.ui.visual_effects.t as f32);
        }
        self.gfx.water.draw_surface(&self.scene.world.water, &surface_blocks, self.ui.visual_effects.t as f32);
        self.scene.world.river_life.draw_on_surface();
        self.draw_floating(screen_y);
        self.draw_blocks();

        if let CrossyRulesetFST::Lobby { raft_pos, .. } = &committed.rules_state.fst {
            let players_in_ready_zone = view.player_states.iter().filter(|(_, x)| crossy_multi_core::crossy_ruleset::player_in_lobby_ready_zone(x)).count();
            let total_player_count = view.player_states.count_populated();

            if (!self.trailer_mode && total_player_count >= committed.rules_state.config.minimum_players as usize)
            {
                let pos = V2::new(*raft_pos, 10.0) * 8.0 + V2::new(1.0, 6.0) * 8.0;
                let image_index = players_in_ready_zone + 1;
                if (image_index > 9) {
                    // error aahhhh
                    // @Todo cap number of players
                }
                else {
                    sprites::draw("font_linsenn_m5x7_numbers", image_index, pos.x, pos.y);
                }
                let pos = pos + V2::new(6.0, 0.0);
                sprites::draw("font_linsenn_m5x7_numbers", 0, pos.x, pos.y);
                let pos = pos + V2::new(6.0, 0.0);
                let image_index = total_player_count + 1;
                sprites::draw("font_linsenn_m5x7_numbers", image_index, pos.x, pos.y);
            }
        }

        self.ui.big_text_controller.draw_lower();
        self.actor_controller.draw();

        // The fumes under the cars and players, so they stay crisp on top.
        self.gfx.road_air.draw_fumes(&self.scene.world.road_air, camera_target);
        self.draw_arena_bunting();
        self.draw_flies_world();
        let entities_block = crate::timed_block!("DrawEntities");
        self.draw_entities(true);
        drop(entities_block);
        self.draw_prize_marker();
        self.draw_sail_cutouts();

        if crate::bot_config::bot_config().debug_view {
            self.draw_bot_plans();
        }

        raylib_sys::EndMode2D();

        // Players off the screen but still alive, in bubbles at its edge.
        let camera = self.session.camera.to_raylib();
        crate::offscreen::draw(&self.scene.world.entities.players, V2::new(camera.target.x, camera.target.y));
        self.draw_flies_hud();

        if let Some(t_leave_title_screen) = self.t_leave_title_screen && self.t > (t_leave_title_screen + 45) && self.scene.world.entities.players.inner.len() == 0
        {
            let bpos = V2::new(60.0, 60.0);
            let pos = bpos - V2::new(20.0, 0.0) + V2::norm_from_angle(self.t as f32 * 0.1);
            sprites::draw_p("keys_arrows", 0, pos);
            let pos = bpos + V2::new(20.0, 0.0) + V2::norm_from_angle(self.t as f32 * 0.1 + 3.141);
            sprites::draw_p("keys_wasd", 0, pos);
            let pos = bpos + V2::new(00.0, 20.0) + V2::norm_from_angle(self.t as f32 * 0.1 + 3.141 * 0.6);
            sprites::draw_p("keys_gamepad", 0, pos);
        }

        if let Some(title) = self.title_screen.as_ref() {
            title.draw();
        }

        self.ui.big_text_controller.draw();
        self.draw_net_message();

        {
            let settings = crate::settings::get();
            if (settings.flashing && self.ui.visual_effects.whiteout > 0 && !visual_effects_config().whiteout_palette_swap) {
                raylib_sys::DrawRectangle(0, 0, 160, 160, WHITE);
            }
        }

        if let Some(pause) = self.pause.as_ref() {
            pause.draw();
        }
    }}
}

pub struct Camera {
    x: f32,
    y: f32,
    x_mod: f32,
    y_mod: f32,
    target_y: f32,
    t: i32,
    k: f32,
}

impl Camera {
    pub fn new() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            x_mod: 0.0,
            y_mod: 0.0,
            target_y: 0.0,
            t: 0,
            k: camera_config().follow_k,
        }
    }

    pub fn tick(&mut self, m_rules_state: Option<&RulesState>, visual_effects: &VisualEffects, transitions: &StateTransition) {
        self.t += 1;
        let cfg = camera_config();

        if let Some(rules_state) = m_rules_state {
            self.target_y = match &rules_state.fst {
                CrossyRulesetFST::RoundWarmup(state) => {
                    let remaining_s = state.remaining_ticks as f32 / TICKS_PER_SECOND as f32;
                    let t = ((remaining_s - cfg.warmup_pan_start_s) / cfg.warmup_pan_duration_s).max(0.0);
                    (-cfg.warmup_pan_rows * (t * t)).max(-CAMERA_MAX_ROWS_ABOVE_SCREEN as f32)
                },
                CrossyRulesetFST::Round(round_state) => {
                    round_state.screen_y as f32
                },
                CrossyRulesetFST::RoundCooldown(round_state) => {
                    round_state.round_state.screen_y as f32
                },
                _ => 0.0
            };

            self.k = match &rules_state.fst {
                CrossyRulesetFST::Lobby{ .. } => {
                    dan_lerp(self.k, cfg.follow_k, cfg.lobby_k_ease)
                },
                _ => cfg.follow_k
            };
        }

        self.x = 0.0;

        if transitions.into_round {
            self.y = self.target_y * 8.0
        }
        else {
            self.y = dan_lerp(self.y, self.target_y * 8.0, self.k);
        }

        // Never further above the rules' screen than the map is generated: when a new round starts the camera is
        // still up where the last one ended, and jumps down to here (then pans down to the start as usual).
        if let Some(rules_state) = m_rules_state {
            let min_y = ((rules_state.fst.get_screen_y() - CAMERA_MAX_ROWS_ABOVE_SCREEN) * 8) as f32;
            self.y = self.y.max(min_y);
        }

        self.x_mod = self.x;
        self.y_mod = self.y;

        let settings = crate::settings::get();
        if (settings.screenshake && visual_effects.screenshake > 0.01) {
            //self.screen_shake_t -= 1.0;
            //let dir = *FroggyRand::new(self.t as u64).choose((), &[-1.0, 1.0]) as f32;
            //self.x = 1.0 / (visual_effects.screenshake + 1.0) * dir;

            let dir = FroggyRand::new(self.t as u64).gen_unit(0) * std::f32::consts::TAU;
            let mag = visual_effects.screenshake * cfg.screenshake_mult;
            let offset = V2::norm_from_angle(dir) * mag;
            self.x_mod = self.x + offset.x;
            self.y_mod = self.y + offset.y;
        }
    }

    pub fn to_raylib(&self) -> raylib_sys::Camera2D {
        raylib_sys::Camera2D {
            offset: raylib_sys::Vector2::zero(),
            target: raylib_sys::Vector2 { x: self.x_mod, y: self.y_mod },
            rotation: 0.0,
            zoom: 1.0,

        }
    }
}

pub struct VisualEffects {
    pub t: i32,
    pub whiteout: i32,
    pub screenshake: f32,
    pub noise: f32,
    // Read by the glitch pass (screen_shader::GlitchShader). 0 is off.
    pub tear: f32,
    pub palette_scramble: f32,

    pub controller_vibrations: Vec<f32>,

    #[cfg(feature = "steam")]
    pub steam_controller_vibrations: crate::steam::SteamControllerMap<f32>,
}

impl Default for VisualEffects {
    fn default() -> Self {
        let mut vibration = Vec::new();
        for _i in 0..4 {
            vibration.push(0.0);
        }

        Self {
            t: 0,
            whiteout: 0,
            screenshake: 0.0,
            noise: 0.0,
            tear: 0.0,
            palette_scramble: 0.0,
            controller_vibrations: vibration,

            #[cfg(feature = "steam")]
            steam_controller_vibrations: Default::default(),
        }
    }
}

impl VisualEffects {
    pub fn whiteout(&mut self) {
        let cfg = visual_effects_config();
        if cfg.whiteout_palette_swap {
            self.palette_scramble = self.palette_scramble.max(cfg.palette_scramble);
        }
        else {
            self.whiteout = self.whiteout.max(cfg.whiteout_frames);
        }
    }

    pub fn screenshake(&mut self) {
        let cfg = visual_effects_config();
        self.screenshake = self.screenshake.max(cfg.screenshake);
        self.noise = self.noise.max(cfg.noise);
        self.tear = self.tear.max(cfg.tear);
    }

    pub fn glitch_params(&self) -> crate::screen_shader::GlitchParams {
        crate::screen_shader::GlitchParams {
            tear: self.tear,
            palette_scramble: self.palette_scramble,
        }
    }

    pub fn noise(&mut self) {
        self.noise = self.noise.max(visual_effects_config().noise);
    }

    pub fn set_gamepad_vibration(&mut self, m_controller_id: Option<i32>, m_steam_controller_id: Option<u64>)
    {
        let vibration = visual_effects_config().vibration;
        if let Some(controller_id) = m_controller_id {
            self.controller_vibrations[controller_id as usize] = vibration;
        }

        #[cfg(feature = "steam")]
        if let Some(steam_controller_id) = m_steam_controller_id {
            if let Some(i) = self.steam_controller_vibrations.find(steam_controller_id) {
                self.steam_controller_vibrations.inner[i].1 = Some(vibration);
            }
            else {
                if let Some(i) = self.steam_controller_vibrations.find_next_free() {
                    self.steam_controller_vibrations.inner[i] = (steam_controller_id, Some(vibration));
                }
                else {
                    // Will we ever hit this?
                    debug_assert!(false);
                }
            }
        }
    }

    pub fn tick(&mut self) {
        self.t += 1;

        let cfg = visual_effects_config();
        self.whiteout = (self.whiteout - 1).max(0);
        self.screenshake *= cfg.screenshake_decay;
        self.noise *= cfg.noise_decay;
        self.tear *= cfg.tear_decay;
        self.palette_scramble *= cfg.palette_scramble_decay;

        let settings = crate::settings::get();
        if (settings.vibration) {
            let mult = cfg.vibration_decay;

            for (i, x) in self.controller_vibrations.iter_mut().enumerate() {
                *x *= mult;

                let id = i as i32;
                #[cfg(target_os="windows")]
                unsafe {
                    if raylib_sys::IsGamepadAvailable(id) {
                        let value = get_vibration_speed(*x);

                        // Lifted from
                        //https://github.com/machlibs/rumble/blob/main/src/up_rumble.h
                        // Call win32 directly
                        let x = windows_sys::Win32::UI::Input::XboxController::XINPUT_VIBRATION {
                            wLeftMotorSpeed: value,
                            wRightMotorSpeed: value,
                        };
                        windows_sys::Win32::UI::Input::XboxController::XInputSetState(id as u32, std::ptr::from_ref(&x));
                    }
                }
            }

            #[cfg(feature = "steam")]
            for ((steam_controller_id, m_vibration)) in self.steam_controller_vibrations.inner.iter_mut() {
                if let Some(x) = m_vibration {
                    *x *= mult;
                    let value = get_vibration_speed(*x);
                    crate::steam::set_vibration(*steam_controller_id, value);
                }
            }
        }
    }
}

fn get_vibration_speed(x: f32) -> u16 {
    let clamped = x.clamp(0.0, 1.0);

    if clamped < 0.01 {
        return 0;
    }

    (clamped * u16::MAX as f32).floor() as u16
}

// What changed in the committed rules state since last tick, for the camera.
#[derive(Default)]
pub struct StateTransition {
    // The committed rules state went into a round this tick (the camera snaps to its start).
    pub into_round: bool,
}

impl StateTransition {
    pub fn new(current: &CrossyRulesetFST, prev: &Option<CrossyRulesetFST>) -> Self {
        Self {
            into_round: matches!(current, CrossyRulesetFST::Round { .. }) && !matches!(prev, Some(CrossyRulesetFST::Round { .. })),
        }
    }
}

// Where a standing toad's tongue tip is drawn: growing smoothly between whole tiles (core's tongue_progress), or
// where it's stopped (short of a wall or toad, or on the prize).
fn tongue_tip(player: &crossy_multi_core::player::PlayerState, mouth: V2, frame_id: u32, state: &crossy_multi_core::flies::FliesState, player_states: &crossy_multi_core::player_id_map::PlayerIdMap<crossy_multi_core::player::PlayerState>, map: &Map) -> Option<V2> {
    use crossy_multi_core::flies;
    let tongue = flies::tongue(player, frame_id, state, player_states, map);
    let tiles = tongue.drawn_tiles(player, frame_id);
    if tiles <= 0.0 {
        return None;
    }
    Some(mouth + facing_step(player.facing)? * tiles)
}

// Where a toad's tongue going back in is drawn (FliesPlayerState::retract; the game has it in at once): from where it was,
// reeling in at tongue_retract_ticks_per_tile, while they stand; and whether there's a fly on its tip.
fn retracting_tongue_tip(player: &crossy_multi_core::player::PlayerState, mouth: V2, frame_id: u32) -> Option<(V2, bool)> {
    let crossy_multi_core::player::MinigameState::Flies(flies_player) = &player.minigame else {
        return None;
    };
    let retract = flies_player.retract?;
    if player.move_state != crossy_multi_core::player::MoveState::Stationary {
        return None;
    }
    let per_tile = flies_hud_config().tongue_retract_ticks_per_tile.max(0.01);
    let tiles = retract.tiles as f32 - frame_id.saturating_sub(retract.frame) as f32 / per_tile;
    if tiles <= 0.0 {
        return None;
    }
    Some((mouth + facing_step(player.facing)? * tiles, retract.fly))
}

// A tile's step the way a toad faces, in pixels.
fn facing_step(facing: crossy_multi_core::Input) -> Option<V2> {
    match facing {
        crossy_multi_core::Input::Up => Some(V2::new(0.0, -8.0)),
        crossy_multi_core::Input::Down => Some(V2::new(0.0, 8.0)),
        crossy_multi_core::Input::Left => Some(V2::new(-8.0, 0.0)),
        crossy_multi_core::Input::Right => Some(V2::new(8.0, 0.0)),
        crossy_multi_core::Input::None => None,
    }
}

fn tile_centre(tile: crossy_multi_core::CoordPos) -> V2 {
    V2::new(tile.x as f32, tile.y as f32) * 8.0 + V2::new(4.0, 4.0)
}

// A flies minigame tongue, from a mouth to its tip.

// Block/lava stage pieces, drawn in code from BlockStageColorsConfig so walls and pushable blocks look distinct
// from the starting gate's block sprite.
unsafe fn draw_stage_wall(px : i32, py : i32, cfg : &BlockStageColorsConfig) {
    unsafe {
        raylib_sys::DrawRectangle(px, py, 8, 8, *cfg.wall_base);
        raylib_sys::DrawRectangle(px, py, 8, 1, *cfg.wall_light);
        raylib_sys::DrawRectangle(px, py + 1, 1, 6, *cfg.wall_light);
        raylib_sys::DrawRectangle(px, py + 7, 8, 1, *cfg.wall_dark);
        raylib_sys::DrawRectangle(px + 7, py + 1, 1, 6, *cfg.wall_dark);
        raylib_sys::DrawRectangle(px + 1, py + 3, 6, 1, *cfg.wall_dark);
        raylib_sys::DrawRectangle(px + 3, py + 4, 1, 3, *cfg.wall_dark);
        raylib_sys::DrawRectangle(px + 5, py + 4, 1, 3, *cfg.wall_dark);
    }
}

unsafe fn draw_stage_block(px : i32, py : i32, cfg : &BlockStageColorsConfig) {
    unsafe {
        raylib_sys::DrawRectangle(px, py, 8, 8, *cfg.block_dark);
        raylib_sys::DrawRectangle(px + 1, py + 1, 6, 6, *cfg.block_base);
        raylib_sys::DrawRectangle(px + 1, py + 1, 6, 1, *cfg.block_light);
        raylib_sys::DrawRectangle(px + 1, py + 1, 1, 6, *cfg.block_light);
        raylib_sys::DrawRectangle(px + 2, py + 4, 4, 1, *cfg.block_dark);
        raylib_sys::DrawRectangle(px + 4, py + 5, 1, 1, *cfg.block_dark);
        raylib_sys::DrawRectangle(px + 6, py + 6, 1, 1, *cfg.block_dark);
    }
}

// Small rocks used as the block/lava stage's NoBlock floor props (STAGE_ROCK_FRAMES variants). Drawn from the stage
// palette so they sit with the biome's other tiles; flip mirrors them horizontally.
unsafe fn stage_rock_rect(px : i32, py : i32, flipped : bool, x : i32, y : i32, w : i32, h : i32, col : raylib_sys::Color) {
    unsafe {
        let rx = if flipped { 8 - x - w } else { x };
        raylib_sys::DrawRectangle(px + rx, py + y, w, h, col);
    }
}

pub unsafe fn draw_stage_rock(px : i32, py : i32, variant : i32, flipped : bool) { unsafe {
    let cfg = block_stage_colors_config();
    let base = *cfg.wall_base;
    let light = *cfg.wall_light;
    let dark = *cfg.wall_dark;
    let ember = *cfg.bridge_ember;
    let v = variant.rem_euclid(crate::entities::STAGE_ROCK_FRAMES as i32);
    match v {
        0 => {
            stage_rock_rect(px, py, flipped, 2, 4, 4, 3, dark);
            stage_rock_rect(px, py, flipped, 2, 4, 3, 2, base);
            stage_rock_rect(px, py, flipped, 3, 4, 2, 1, light);
        }
        1 => {
            stage_rock_rect(px, py, flipped, 1, 5, 3, 2, dark);
            stage_rock_rect(px, py, flipped, 1, 5, 2, 1, base);
            stage_rock_rect(px, py, flipped, 2, 4, 1, 1, light);
            stage_rock_rect(px, py, flipped, 5, 4, 2, 3, dark);
            stage_rock_rect(px, py, flipped, 5, 4, 2, 2, base);
            stage_rock_rect(px, py, flipped, 5, 4, 1, 1, light);
        }
        2 => {
            stage_rock_rect(px, py, flipped, 1, 4, 5, 3, dark);
            stage_rock_rect(px, py, flipped, 2, 3, 3, 1, base);
            stage_rock_rect(px, py, flipped, 1, 4, 4, 2, base);
            stage_rock_rect(px, py, flipped, 2, 4, 2, 1, light);
            stage_rock_rect(px, py, flipped, 4, 5, 1, 1, dark);
        }
        3 => {
            stage_rock_rect(px, py, flipped, 0, 6, 2, 1, dark);
            stage_rock_rect(px, py, flipped, 2, 5, 2, 2, dark);
            stage_rock_rect(px, py, flipped, 2, 5, 2, 1, base);
            stage_rock_rect(px, py, flipped, 5, 6, 2, 1, dark);
            stage_rock_rect(px, py, flipped, 3, 6, 1, 1, light);
        }
        4 => {
            stage_rock_rect(px, py, flipped, 2, 5, 4, 2, dark);
            stage_rock_rect(px, py, flipped, 3, 3, 2, 2, dark);
            stage_rock_rect(px, py, flipped, 3, 4, 2, 2, base);
            stage_rock_rect(px, py, flipped, 2, 5, 2, 1, base);
            stage_rock_rect(px, py, flipped, 3, 4, 1, 1, light);
        }
        _ => {
            stage_rock_rect(px, py, flipped, 1, 4, 4, 3, dark);
            stage_rock_rect(px, py, flipped, 2, 3, 2, 1, base);
            stage_rock_rect(px, py, flipped, 1, 4, 3, 2, base);
            stage_rock_rect(px, py, flipped, 2, 4, 1, 1, light);
            stage_rock_rect(px, py, flipped, 4, 5, 1, 1, ember);
        }
    }
}}

unsafe fn draw_stage_bridge(px : i32, py : i32, cfg : &BlockStageColorsConfig) {
    unsafe {
        raylib_sys::DrawRectangle(px, py, 8, 8, *cfg.bridge_base);
        raylib_sys::DrawRectangle(px, py, 8, 1, *cfg.bridge_light);
        raylib_sys::DrawRectangle(px, py + 7, 8, 1, *cfg.bridge_ember);
        raylib_sys::DrawRectangle(px + 1, py + 2, 2, 2, *cfg.bridge_light);
        raylib_sys::DrawRectangle(px + 5, py + 4, 2, 2, *cfg.bridge_light);
        raylib_sys::DrawRectangle(px + 0, py + 3, 1, 1, *cfg.bridge_ember);
        raylib_sys::DrawRectangle(px + 7, py + 2, 1, 1, *cfg.bridge_ember);
    }
}

fn draw_tongue(mouth: V2, tip: V2) {
    unsafe {
        raylib_sys::DrawLineEx(to_vector2(mouth), to_vector2(tip), 2.0, PINK);
        raylib_sys::DrawCircleV(to_vector2(tip), 2.0, RED);
    }
}

// A fly at a tile position (fractional while it moves), buzzing about with t, its shadow on the ground below; the
// golden one bigger.
fn draw_fly(tile_pos: V2, t: i32, golden: bool) {
    let buzz_t = t as f32;
    let buzz = V2::new((buzz_t * 0.7).sin() * 1.2, (buzz_t * 0.53).cos() * 0.8);
    let pos = tile_pos * 8.0 + V2::new(4.0, 3.0) + buzz;
    let (x, y) = (pos.x.round() as i32, pos.y.round() as i32);
    let (body, size) = if golden { (YELLOW, 3) } else { (BLACK, 2) };
    unsafe {
        // Its shadow on the ground below: following it across, not up and down.
        let cfg = flies_hud_config();
        let shadow_y = (tile_pos.y * 8.0 + cfg.fly_shadow_y).round() as i32;
        let shadow = sprites::with_opacity(BLACK, cfg.fly_shadow_opacity);
        raylib_sys::DrawRectangle(x - 1, shadow_y, size + 2, 1, shadow);
        raylib_sys::DrawRectangle(x, shadow_y + 1, size, 1, shadow);

        // Wings flicker up and down.
        let wing_y = if (t / 2) % 2 == 0 { y - 2 } else { y - 1 };
        raylib_sys::DrawPixel(x - 1, wing_y, WHITE);
        raylib_sys::DrawPixel(x + size, wing_y, WHITE);
        raylib_sys::DrawRectangle(x, y, size, size, body);
        if golden {
            raylib_sys::DrawPixel(x + 1, y + 1, ORANGE);
        }
    }
}

// The flies minigame's clock (FliesHudConfig): the seconds left (rounded up), big and centred at the top; in the
// last seconds, warning coloured, swelling on each second's beep.
fn draw_flies_clock(remaining_ticks: u32) {
    let cfg = flies_hud_config();
    let seconds = (remaining_ticks + TICKS_PER_SECOND - 1) / TICKS_PER_SECOND;
    let mut color = *cfg.clock_color;
    if seconds <= cfg.clock_warn_seconds {
        color = *cfg.clock_warn_color;
    }
    let mut scale = cfg.clock_scale;
    if seconds <= cfg.clock_beep_seconds {
        // Ticks since this second's beep (it came as the seconds changed, remaining_ticks a whole number of seconds).
        let since = (TICKS_PER_SECOND - remaining_ticks % TICKS_PER_SECOND) % TICKS_PER_SECOND;
        scale *= 1.0 + cfg.clock_pulse * (1.0 - since as f32 / TICKS_PER_SECOND as f32);
    }
    let digits = seconds.to_string();
    let width = digits.len() as f32 * 6.0 * scale;
    let height = 9.0 * scale;
    let mut x = (80.0 - width * 0.5).round();
    // Swelling about its middle.
    let y = (cfg.clock_y + 9.0 * cfg.clock_scale * 0.5 - height * 0.5).round();
    for c in digits.chars() {
        let d = c.to_digit(10).unwrap_or(0) as usize;
        sprites::draw_scaled_tinted("font_linsenn_m5x7_numbers", d + 1, x, y, scale, color);
        x += 6.0 * scale;
    }
}

// Where the flies minigame's prize is drawn, in tiles: in the countdown, at its start; in the game, gliding from tile to
// tile over a hop's time.
fn flies_prize_pos(fst: &CrossyRulesetFST, frame_id: u32, map: &Map) -> Option<V2> {
    match fst {
        CrossyRulesetFST::FliesWarmup(_) => {
            let prize = map.arena_layout().golden_fly_start;
            Some(V2::new(prize.x as f32, prize.y as f32))
        }
        CrossyRulesetFST::Flies(state) => {
            let prize = &state.golden_fly;
            let from = V2::new(prize.prev_pos.x as f32, prize.prev_pos.y as f32);
            let to = V2::new(prize.pos.x as f32, prize.pos.y as f32);
            Some(from + (to - from) * prize.slide_t(frame_id))
        }
        _ => None,
    }
}

// The lobby's outfit switchers (game state: CrossyRulesetFST::Lobby) as entities, drawn among the players: one for
// each in the committed state, made when it appears and gone when it does.
fn sync_outfit_switchers(fst: &CrossyRulesetFST, entities: &mut EntityContainer<OutfitSwitcher>) {
    let mut switchers = [None; crossy_multi_core::crossy_ruleset::MAX_OUTFIT_SWITCHERS];
    if let CrossyRulesetFST::Lobby { switchers: lobby, .. } = fst {
        switchers = *lobby;
    }

    let mut gone = Vec::new();
    for entity in entities.inner.iter() {
        let mut found = false;
        for switcher in switchers.iter() {
            if let Some(switcher) = switcher {
                if switcher.pos == entity.pos && switcher.skin == entity.skin {
                    found = true;
                }
            }
        }
        if !found {
            gone.push(entity.id);
        }
    }
    for id in gone {
        entities.delete_entity_id(id);
    }

    for switcher in switchers.iter() {
        let Some(switcher) = switcher else {
            continue;
        };
        let mut found = false;
        for entity in entities.inner.iter() {
            if switcher.pos == entity.pos && switcher.skin == entity.skin {
                found = true;
            }
        }
        if !found {
            let entity = entities.create(Pos::Coord(switcher.pos));
            entity.skin = switcher.skin;
        }
    }
}

#[derive(Debug)]
enum BGMusicMode {
    Lowpassed,
    FadingOutLowpass,
    Normal,
    Paused,
}

struct TitleBGMusic {
    pub music: raylib_sys::Music,
    pub mode: BGMusicMode,

    // Note this should not be relied on, its just to avoid perf issues.
    // repeatedly trying to fetch state.
    pub playing_unsynced: bool,

    // Frames the music has been playing for, the music clock in capture runs.
    frames_played: i64,
}

impl TitleBGMusic {
    pub fn new() -> Self {
        let music = unsafe {
            //let music_path = format!("{}/sounds/mus_jump_at_sun_3.mp3", crate::resource_dir());
            //let music_path = format!("{}/sounds/morrislike_6.mp3", crate::resource_dir());
            let music_path = format!("{}/sounds/morrislike_simple.mp3", crate::resource_dir());
            //let music_path = format!("{}/sounds/snd_viper_full.mp3", crate::resource_dir());
            let mut music = raylib_sys::LoadMusicStream(crate::c_str_leaky(&music_path));
            raylib_sys::SetMusicVolume(music, g_music_volume);
            music.looping = true;
            raylib_sys::AttachAudioStreamProcessor(music.stream, Some(rl_low_pass));
            music
        };

        Self {
            music,
            mode: BGMusicMode::Paused,
            playing_unsynced: false,
            frames_played: 0,
        }
    }

    pub fn current_time_in_secs(&self) -> f32 {
        unsafe {
            if crate::launch_args::deterministic_clock() {
                // The audio stream's clock runs in real time, so title and lobby actors
                // (which hop to the beat) would differ between capture runs.
                let length = raylib_sys::GetMusicTimeLength(self.music).max(1.0);
                return (self.frames_played as f32 / 60.0) % length;
            }

            raylib_sys::GetMusicTimePlayed(self.music)
        }
    }

    pub fn tick(&mut self) {
        unsafe {
            // @Perf
            // Cache
            raylib_sys::SetMusicVolume(self.music, g_music_volume);
        }

        match self.mode {
            BGMusicMode::Lowpassed => {
                unsafe {
                    LP_FREQ = dan_lerp(LP_FREQ, music_config().title_lowpass_hz, music_config().lowpass_k);
                }
            },
            BGMusicMode::FadingOutLowpass => {
                unsafe {
                    LP_FREQ = dan_lerp(LP_FREQ, music_config().open_lowpass_hz, music_config().title_fade_out_lowpass_k);
                }
            },
            BGMusicMode::Normal => {
                unsafe {
                    LP_FREQ = dan_lerp(LP_FREQ, music_config().open_lowpass_hz, music_config().lowpass_k);
                }
            },
            _ => {},
        }

        match self.mode {
            BGMusicMode::Paused => {
                unsafe {
                    if self.playing_unsynced {
                        raylib_sys::PauseMusicStream(self.music);
                        self.playing_unsynced = false;
                    }
                }
            },
            _ => {
                unsafe {
                    if !self.playing_unsynced {
                        raylib_sys::PlayMusicStream(self.music);
                        self.playing_unsynced = true;
                    }
                }
            },
        }

        if self.playing_unsynced {
            self.frames_played += 1;
        }

        unsafe {
            raylib_sys::UpdateMusicStream(self.music);
        }
    }
}

static mut LP_DATA: [f32;2] = [0.0, 0.0];
static mut LP_FREQ: f32 = 100.0;

unsafe extern "C" fn rl_low_pass(buffer: *mut ::std::os::raw::c_void, frames: ::std::os::raw::c_uint) { unsafe {
    let samples = std::slice::from_raw_parts_mut(buffer.cast::<f32>(), frames as usize * 2);
    audio::low_pass(samples, LP_FREQ, &mut *std::ptr::addr_of_mut!(LP_DATA));
}}

// A road row's direction (its inverted), None if row y isn't road. Never asks the map below the bottom of the
// level (row 20), which generates forever.
fn road_direction(map: &crossy_multi_core::map::Map, round_id: u8, y: i32) -> Option<bool> {
    if y >= 20 {
        return None;
    }
    match &map.get_row(round_id, y).row_type {
        RowType::Road(descr) => Some(descr.inverted),
        _ => None,
    }
}
