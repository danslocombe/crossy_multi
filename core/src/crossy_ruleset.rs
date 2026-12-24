use serde::{Deserialize, Serialize};

use crate::game::{PlayerId, Pos, CoordPos, TICKS_PER_SECOND};
use crate::player::{PlayerState, PlayState};
use crate::player_id_map::PlayerIdMap;
use crate::map::{Map, RowType};
use crate::map::block_stage::BlockStageCell;
use crate::blocks::ActiveBlockRegions;
use crate::events::{DeathCause, Event};
use crate::skin::{PlayerSkin, ALL_SKINS};
use froggy_rand::FroggyRand;
use crate::player::MoveState;
use crate::flies::{FliesEndState, FliesState, FliesWarmupState};
use crate::map::ARENA_ROUND_ID;

// An outfit switcher in the lobby: a player standing on it takes its skin, and it goes.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct OutfitSwitcher {
    pub pos : CoordPos,
    pub skin : PlayerSkin,
}

pub const MAX_OUTFIT_SWITCHERS : usize = 4;
// The chance each lobby tick (with players in it) of a new switcher appearing, while there are fewer than the most.
const OUTFIT_SWITCHER_SPAWN_CHANCE : f64 = 0.002;
// Where switchers appear: a free tile with x and y in these ranges (MAX exclusive).
const OUTFIT_SWITCHER_X : (i32, i32) = (3, 16);
const OUTFIT_SWITCHER_Y : (i32, i32) = (5, 9);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct GameConfig {
    pub required_win_count : u8,
    pub minimum_players : u8,
    pub bypass_lobby : bool,
    // Dev only: nobody dies (no cars, rivers or falling off the screen) and nothing blocks (but the screen's edges),
    // so a scripted run can go on as long as it likes (profiling long rounds).
    pub invincible : bool,
    // Prototype: generate block/lava stages in race rounds (off by default while they are being built/tuned).
    pub block_stages : bool,
}

impl Default for GameConfig {
    fn default() -> Self {
        Self {
            required_win_count : 3,
            minimum_players : 2,
            bypass_lobby: false,
            invincible: false,
            block_stages: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LobbyState {
    pub time_with_all_players_in_ready_zone : u32,
}

// The game as a whole. What each player is doing in it (PlayerState::play, wins) is on the player, set by the
// changes of phase here.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WarmupState {
    pub remaining_ticks : u32,
    pub full_ticks : u32,
    pub round_id : u8,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RoundState {
    pub screen_y : i32,
    pub round_id : u8,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CooldownState {
    pub remaining_ticks : u32,

    pub round_state : RoundState,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EndWinnerState {
    pub winner_id : PlayerId,
    pub remaining_ticks : u32,
}

impl EndWinnerState {
    fn new(winner_id : PlayerId) -> Self {
        Self {
            winner_id,
            remaining_ticks: WINNER_TICKS,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EndAllLeftState {
    pub remaining_ticks : u32,
}

impl Default for EndAllLeftState {
    fn default() -> Self {
        Self {
            remaining_ticks: WINNER_TICKS,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum CrossyRulesetFST
{
    Lobby{time_with_all_players_in_ready_zone : u32, raft_pos: f32, switchers : [Option<OutfitSwitcher>; MAX_OUTFIT_SWITCHERS]},
    RoundWarmup(WarmupState),
    Round(RoundState),
    RoundCooldown(CooldownState),
    EndWinner(EndWinnerState),
    EndAllLeft(EndAllLeftState),

    FliesWarmup(FliesWarmupState),
    Flies(FliesState),
    FliesEnd(FliesEndState),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RulesState
{
    pub game_id : u32,
    pub fst : CrossyRulesetFST,
    pub config : GameConfig,
}

// What a client's per-scene presentation is built for: a game, and a round/scene within it. Changes when a new game
// starts (Lobby -> RoundWarmup) and when a round starts (RoundCooldown -> next RoundWarmup), not between a round's
// warmup, play and cooldown. 0 is the lobby and end screens; ARENA_ROUND_ID (255) is the flies minigame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SceneKey {
    pub game_id : u32,
    pub round_id : u8,
}

impl RulesState {
    pub fn scene_key(&self) -> SceneKey {
        SceneKey { game_id : self.game_id, round_id : self.fst.get_round_id() }
    }

    pub fn new(config : GameConfig) -> Self {
        Self {
            game_id: 0,
            fst: CrossyRulesetFST::start(),
            config,
        }
    }
}

// How long each timed state lasts: remaining_ticks counts down one a tick, and the state moves on the tick after it
// reaches 0.
pub const INTRO_COUNTDOWN_TICKS : u32 = 6 * TICKS_PER_SECOND;
const COUNTDOWN_TICKS : u32 = 3 * TICKS_PER_SECOND;
const COOLDOWN_TICKS : u32 = 4 * TICKS_PER_SECOND;
pub const WINNER_TICKS : u32 = 3 * TICKS_PER_SECOND;

use CrossyRulesetFST::*;

impl RulesState
{
    // events: what happened, added to (see events.rs).
    pub fn tick(&self, frame_id : u32, player_states : &mut PlayerIdMap<PlayerState>, map : &Map, blocks : &ActiveBlockRegions, events : &mut Vec<Event>) -> Self {
        let new_fst = self.fst.tick(frame_id, player_states, map, blocks, &self.config, events);

        if (self.fst.in_lobby() && !new_fst.in_lobby())
        {
            // Went from non-lobby back to lobby
            // Increment the game id

            Self {
                game_id: self.game_id + 1,
                fst: new_fst,
                config: self.config.clone(),
            }
        }
        else
        {
            Self {
                game_id: self.game_id,
                fst: new_fst,
                config: self.config.clone(),
            }
        }
    }
}

impl CrossyRulesetFST
{
    pub fn start() -> Self {
        Lobby{
            time_with_all_players_in_ready_zone: 0,
            raft_pos: 8.0,
            switchers: [None; MAX_OUTFIT_SWITCHERS],
        }
    }

    pub fn tick(&self, frame_id : u32, player_states : &mut PlayerIdMap<PlayerState>, map : &Map, blocks : &ActiveBlockRegions, game_config : &GameConfig, events : &mut Vec<Event>) -> Self {
        match self {
            Lobby{time_with_all_players_in_ready_zone, raft_pos, switchers} => {

                // "kill players" by removing them from the lobby
                let mut to_kill = Vec::new();
                for (id, state) in player_states.iter() {
                    if let Pos::Coord(coord_pos) = &state.pos {
                        let row = map.get_row(0, coord_pos.y);
                        if let RowType::LobbyRiver = row.row_type {
                            debug_log!("Killing {:?}",id);
                            to_kill.push(id);
                        }
                    }
                }

                for kill in to_kill {
                    player_states.remove(kill);
                    events.push(Event::Death { player : kill, cause : DeathCause::River });
                    events.push(Event::Left { player : kill });
                }

                let mut switchers = *switchers;
                tick_outfit_switchers(frame_id, &mut switchers, player_states, events);

                // Bypassing the lobby, the round starts as soon as there are enough players (one alone would be the
                // last one standing at once).
                let enough_players = player_states.count_populated() >= game_config.minimum_players as usize;
                let bypass = game_config.bypass_lobby && enough_players;
                let all_in_ready_zone = player_states.iter().all(|(_, x)| player_in_lobby_ready_zone(x));
                //println!("states {:#?}", player_states);
                //println!("All in ready zone {}, enough players {}", all_in_ready_zone, enough_players);

                if bypass || (enough_players && all_in_ready_zone) {
                    //if bypass || (*time_with_all_players_in_ready_zone > 120) {
                    if bypass || (*time_with_all_players_in_ready_zone > 40) {
                        if (*raft_pos > 20.0) {
                            debug_log!("Starting Game! ...");
                            debug_log!("Player States {:?}", player_states);

                            set_wins(player_states, 0);
                            set_play(player_states, PlayState::Playing);
                            reset_positions(player_states, ResetPositionTarget::RacePositions);

                            events.push(Event::RoundCountdown { round_id : 1 });
                            RoundWarmup(WarmupState {
                                remaining_ticks : INTRO_COUNTDOWN_TICKS,
                                full_ticks: INTRO_COUNTDOWN_TICKS,
                                round_id : 1,
                            })
                        }
                        else {
                            Lobby{
                                time_with_all_players_in_ready_zone: time_with_all_players_in_ready_zone + 1,
                                raft_pos: *raft_pos + 0.05,
                                switchers,
                            }
                        }
                    }
                    else {
                        Lobby{
                            time_with_all_players_in_ready_zone: time_with_all_players_in_ready_zone + 1,
                            raft_pos: dan_lerp(*raft_pos, 8.0, 50.0),
                            switchers,
                        }
                    }
                }
                else {
                    Lobby{
                        time_with_all_players_in_ready_zone: (*time_with_all_players_in_ready_zone as f32 * 0.8).round() as u32,
                        raft_pos: dan_lerp(*raft_pos, 8.0, 50.0),
                        switchers,
                    }
                }
            },
            RoundWarmup(state) => {
                if not_enough_players(player_states, game_config) {
                    return end_all_left(player_states);
                }
                match state.remaining_ticks.checked_sub(1) {
                    Some(remaining_ticks) => {
                        // The last three seconds count down: 3, 2, 1 (seconds_left 2, 1, 0), then the round starts.
                        let seconds_left = remaining_ticks / TICKS_PER_SECOND;
                        if seconds_left != state.remaining_ticks / TICKS_PER_SECOND && seconds_left <= 2 {
                            events.push(Event::Countdown { round_id : state.round_id, seconds_left : seconds_left as u8 });
                        }
                        RoundWarmup(WarmupState {
                            remaining_ticks,
                            full_ticks: state.full_ticks,
                            round_id : state.round_id,
                        })
                    }
                    _ => {
                        // The lineup's the countdown's: whoever joined during it waits for the next round.
                        events.push(Event::RoundStarted { round_id : state.round_id });
                        Round(RoundState {
                            screen_y : 0,
                            round_id : state.round_id,
                        })
                    }
                }
            },
            Round(state) => {
                if not_enough_players(player_states, game_config) {
                    return end_all_left(player_states);
                }

                let mut new_state = state.clone();
                new_state.screen_y = update_screen_y(new_state.screen_y, player_states);

                if !game_config.invincible {
                    kill_players(frame_id, new_state.round_id, map, blocks, player_states, new_state.screen_y, self, events);
                }

                if (count_playing(player_states) < game_config.minimum_players as usize) {
                    events.push(Event::RoundEnded { round_id : new_state.round_id, winner : first_playing(player_states) });
                    RoundCooldown(CooldownState {
                        remaining_ticks : COOLDOWN_TICKS,
                        round_state : new_state,
                    })
                }
                else {
                    Round(new_state)
                }
            },
            RoundCooldown(state) => {
                if not_enough_players(player_states, game_config) {
                    return end_all_left(player_states);
                }
                let mut new_state = state.clone();
                new_state.round_state.screen_y = update_screen_y(new_state.round_state.screen_y, player_states);
                if !game_config.invincible {
                    kill_players(frame_id, state.round_state.round_id, map, blocks, player_states, new_state.round_state.screen_y, &self, events);
                }

                match state.remaining_ticks.checked_sub(1) {
                    Some(remaining_ticks) => {
                        RoundCooldown(CooldownState {
                            remaining_ticks,
                            round_state : new_state.round_state,
                        })
                    }
                    _ => {
                        // At most one player is still playing here: the winner
                        if let Some(winner_id) = first_playing(player_states) {
                            let winner = player_states.get_mut(winner_id).unwrap();
                            let new_count = winner.wins + 1;
                            debug_log!("Going to next round, winner player={:?} count={}", winner_id, new_count);
                            events.push(Event::RoundWon { player : winner_id, wins : new_count });
                            if (new_count >= game_config.required_win_count) {
                                debug_log!("Going to end state");
                                reset_positions(player_states, ResetPositionTarget::LobbyPositions);
                                set_wins(player_states, 0);
                                set_winner_screen_play(player_states, winner_id);
                                events.push(Event::GameWon { player : winner_id });
                                return EndWinner(EndWinnerState::new(winner_id));
                            }
                            winner.wins = new_count;
                        }

                        // Everyone's in the next round's lineup: the round's losers and whoever joined during it.
                        set_play(player_states, PlayState::Playing);
                        reset_positions(player_states, ResetPositionTarget::RacePositions);

                        events.push(Event::RoundCountdown { round_id : new_state.round_state.round_id + 1 });
                        RoundWarmup(WarmupState {
                            remaining_ticks : COUNTDOWN_TICKS,
                            full_ticks: COUNTDOWN_TICKS,
                            round_id : new_state.round_state.round_id + 1,
                        })
                    }
                }
            },
            EndWinner(state) => {
                match state.remaining_ticks.checked_sub(1) {
                    Some(remaining_ticks) => {
                        EndWinner(EndWinnerState {
                            remaining_ticks,
                            winner_id : state.winner_id,
                        })
                    }
                    _ => {
                        // Reset to lobby
                        reset_positions(player_states, ResetPositionTarget::LobbyPositions);
                        set_play(player_states, PlayState::Playing);
                        events.push(Event::BackToLobby);
                        Self::start()
                    }
                }
            },
            EndAllLeft(state) => {
                match state.remaining_ticks.checked_sub(1) {
                    Some(remaining_ticks) => {
                        EndAllLeft(EndAllLeftState {
                            remaining_ticks,
                        })
                    }
                    _ => {
                        // Reset to lobby
                        reset_positions(player_states, ResetPositionTarget::LobbyPositions);
                        events.push(Event::BackToLobby);
                        Self::start()
                    }
                }
            }
            FliesWarmup(state) => crate::flies::tick_warmup(frame_id, state, player_states, map, events),
            Flies(state) => crate::flies::tick(frame_id, state, player_states, map, events),
            FliesEnd(state) => crate::flies::tick_end(state, player_states, events),
        }
    }

    // Whether players can move: not in the flies minigame's countdown or results.
    pub fn players_can_move(&self) -> bool {
        match self {
            FliesWarmup(_) | FliesEnd(_) => false,
            _ => true,
        }
    }

    pub fn get_round_id(&self) -> u8 {
        match self {
            RoundWarmup(x) => x.round_id,
            Round(x) => x.round_id,
            RoundCooldown(x) => x.round_state.round_id,
            FliesWarmup(_) | Flies(_) | FliesEnd(_) => ARENA_ROUND_ID,
            _ => 0,
        }
    }

    // A player joining now: in the lobby (and the all-left screen, on its way back to it) they're straight in; in a
    // game, they wait for the next lineup.
    pub fn joiner_play(&self) -> PlayState {
        match self {
            Lobby{..} | EndAllLeft(_) => PlayState::Playing,
            RoundWarmup(_) | Round(_) | RoundCooldown(_) | EndWinner(_) => PlayState::Waiting,
            FliesWarmup(_) | Flies(_) | FliesEnd(_) => PlayState::Waiting,
        }
    }

    pub fn get_screen_y(&self) -> i32 {
        match self {
            Lobby{..} => 0,
            RoundWarmup(_) => 0,
            Round(state) => state.screen_y,
            RoundCooldown(state) => state.round_state.screen_y,
            EndWinner(_) => 0,
            EndAllLeft(_) => 0,
            FliesWarmup(_) | Flies(_) | FliesEnd(_) => 0,
        }
    }

    pub fn same_variant(&self, other : &Self) -> bool {
        match (self, other) {
            (Lobby{..}, Lobby{..}) => true,
            (RoundWarmup(_), RoundWarmup(_)) => true,
            (Round(_), Round(_)) => true,
            (RoundCooldown(_), RoundCooldown(_)) => true,
            (EndWinner(_), EndWinner(_)) => true,
            (EndAllLeft(_), EndAllLeft(_)) => true,
            (FliesWarmup(_), FliesWarmup(_)) => true,
            (Flies(_), Flies(_)) => true,
            (FliesEnd(_), FliesEnd(_)) => true,
            _ => false,
        }
    }

    pub fn in_lobby(&self) -> bool {
        match self {
            CrossyRulesetFST::Lobby{..} => true,
            _ => false,
        }
    }
}

enum ResetPositionTarget {
    LobbyPositions,
    RacePositions,
}

// Everyone back in a line: one column each by bucket (the first at x 10 less half the line), so the line keeps its
// gaps where players have left.
fn reset_positions(player_states : &mut PlayerIdMap<PlayerState>, target : ResetPositionTarget) {
    let mut last_column = 0;
    for id in player_states.valid_ids() {
        last_column = last_column.max(column(player_states, id));
    }

    for id in player_states.valid_ids() {
        let x = column(player_states, id) + 9 - last_column / 2;
        let player_state = player_states.get_mut(id).unwrap();

        let y = match target
        {
            ResetPositionTarget::LobbyPositions => 11,
            ResetPositionTarget::RacePositions => 16,
        };

        player_state.reset_to_pos(Pos::Coord(CoordPos{x, y}));
    }
}

// A player's place in a line of everyone, from 1: their bucket.
fn column(player_states : &PlayerIdMap<PlayerState>, id : PlayerId) -> i32 {
    player_states.bucket_of(id).unwrap() as i32 + 1
}

// The screen's top (screen_y) stays at least this many rows above every live player.
pub const SCREEN_Y_BUFFER : i32 = 6;

// A player dies once they're more than this many rows below the bottom of the screen.
pub const SCREEN_KILL_BUFFER : i32 = 4;

// Back to the lobby from a minigame: everyone on the lobby's line, in, with no wins.
pub fn back_to_lobby(player_states : &mut PlayerIdMap<PlayerState>) -> CrossyRulesetFST {
    reset_positions(player_states, ResetPositionTarget::LobbyPositions);
    set_wins(player_states, 0);
    set_play(player_states, PlayState::Playing);
    CrossyRulesetFST::start()
}

// Fewer players in the game than it needs, because people left (a game only starts with enough). Waiting players
// count: they're in the next lineup.
fn not_enough_players(player_states : &PlayerIdMap<PlayerState>, game_config : &GameConfig) -> bool {
    player_states.count_populated() < game_config.minimum_players as usize
}

// The game's over because too many left (in the countdown, a round or its cooldown): back to the lobby, through the
// all-left screen. On the lobby's map (round 0), so whoever's left goes back to the lobby's line, as for the winner
// screen: left where they were, they'd stand (or float on a log) in the round's rows, which a machine joining now has
// never generated. Nobody wins.
fn end_all_left(player_states : &mut PlayerIdMap<PlayerState>) -> CrossyRulesetFST {
    reset_positions(player_states, ResetPositionTarget::LobbyPositions);
    set_wins(player_states, 0);
    set_play(player_states, PlayState::Playing);
    EndAllLeft(EndAllLeftState::default())
}

// Every player's play.
fn set_play(player_states : &mut PlayerIdMap<PlayerState>, play : PlayState) {
    for id in player_states.valid_ids() {
        player_states.get_mut(id).unwrap().play = play;
    }
}

// The winner screen: only the winner's on it.
pub fn set_winner_screen_play(player_states : &mut PlayerIdMap<PlayerState>, winner_id : PlayerId) {
    for id in player_states.valid_ids() {
        let play = if id == winner_id { PlayState::Playing } else { PlayState::Waiting };
        player_states.get_mut(id).unwrap().play = play;
    }
}

fn set_wins(player_states : &mut PlayerIdMap<PlayerState>, wins : u8) {
    for id in player_states.valid_ids() {
        player_states.get_mut(id).unwrap().wins = wins;
    }
}

fn count_playing(player_states : &PlayerIdMap<PlayerState>) -> usize {
    let mut count = 0;
    for (_, player) in player_states.iter() {
        if player.play == PlayState::Playing {
            count += 1;
        }
    }
    count
}

fn update_screen_y(mut screen_y : i32, player_states : &PlayerIdMap<PlayerState>) -> i32 {
    for (_, player) in player_states.iter() {
        if player.play == PlayState::Playing {
            let y = match &player.pos {
                Pos::Coord(pos) => pos.y,
                Pos::Lillipad(lilli) => lilli.y,
                _ => {
                    unreachable!()
                }
            };

            screen_y = screen_y.min(y - SCREEN_Y_BUFFER);
        }
    }

    screen_y
}

// Whether the rules kill this player this tick (kill_cause). Only reads, so bots can ask about future ticks.
pub fn should_kill(frame_id : u32, round_id : u8, map : &Map, blocks : &ActiveBlockRegions, player_state : &PlayerState, screen_y : i32, ruleset_fst: &CrossyRulesetFST) -> bool {
    kill_cause(frame_id, round_id, map, blocks, player_state, screen_y, ruleset_fst).is_some()
}

// Why the rules kill this player this tick, if they do: in a river or unfilled lava, hit by a car (at where they're
// hopping to, to be generous), carried off the screen on a log, or fallen off the bottom of the screen.
pub fn kill_cause(frame_id : u32, round_id : u8, map : &Map, blocks : &ActiveBlockRegions, player_state : &PlayerState, screen_y : i32, ruleset_fst: &CrossyRulesetFST) -> Option<DeathCause> {
    // TODO also check position you are moving to
    //if let Stationary = player_state.move_state {
        match &player_state.pos {
            Pos::Coord(coord_pos) => {
                let CoordPos{x : _x, y} = *coord_pos;
                if y > screen_y + crate::SCREEN_SIZE + SCREEN_KILL_BUFFER {
                    return Some(DeathCause::BelowScreen);
                }

                let row = map.get_row(round_id, y);
                if let RowType::River(_) = row.row_type {
                    return Some(DeathCause::River);
                }
                if let Some(BlockStageCell::Lava) = map.block_stage_cell(round_id, *coord_pos) {
                    if !blocks.has_bridge_at(*coord_pos) {
                        return Some(DeathCause::Lava);
                    }
                }

                let mut coord_pos_to_check_car_collision = *coord_pos;

                // When the player is moving between spots be more generous to player
                // Check for car collisions at the point they are moving to.
                if let crate::player::MoveState::Moving(moving_state) = &player_state.move_state {
                    if let Pos::Coord(moving_to_coord_pos) = moving_state.target {
                        coord_pos_to_check_car_collision = moving_to_coord_pos;
                    }
                }

                if map.collides_car(frame_id, round_id, coord_pos_to_check_car_collision) {
                    return Some(DeathCause::Car);
                }

                None
            },
            Pos::Lillipad(lillypad_id) => {
                let precise_pos = map.get_lillipad_screen_x(frame_id, lillypad_id, ruleset_fst);
                const KILL_OFF_MAP_THRESH : f64 = 2.5;
                if precise_pos < -KILL_OFF_MAP_THRESH || precise_pos > (160.0 / 8.0 + KILL_OFF_MAP_THRESH) {
                    return Some(DeathCause::CarriedOff);
                }
                None
            },
            _ => {
                unreachable!()
            },
        }
    //}
}

fn kill_players(frame_id : u32, round_id : u8, map : &Map, blocks : &ActiveBlockRegions, player_states : &mut PlayerIdMap<PlayerState>, screen_y : i32, ruleset_fst: &CrossyRulesetFST, events : &mut Vec<Event>) {
    for id in player_states.valid_ids() {
        let player_state = player_states.get_mut(id).unwrap();
        if player_state.play != PlayState::Playing {
            continue;
        }

        if let Some(cause) = kill_cause(frame_id, round_id, map, blocks, player_state, screen_y, ruleset_fst) {
            debug_log!("Killing {:?} at {:?}", id, player_state.pos);
            player_state.play = PlayState::Out;
            events.push(Event::Death { player : id, cause });
        }
    }
}

pub const LOBBY_READ_ZONE_X_MIN : i32 = 7;
pub const LOBBY_READ_ZONE_X_MAX : i32 = 12;
pub const LOBBY_READ_ZONE_Y_MIN : i32 = 12;
pub const LOBBY_READ_ZONE_Y_MAX : i32 = 15;

pub fn player_in_lobby_ready_zone(player : &PlayerState) -> bool {
    /*
    if let Pos::Coord(CoordPos{x, y}) = player.pos {
        x >= LOBBY_READ_ZONE_X_MIN && x <= LOBBY_READ_ZONE_X_MAX
        &&
        y >= LOBBY_READ_ZONE_Y_MIN && y <= LOBBY_READ_ZONE_Y_MAX
    }
    else
    {
        false
    }
    */

    // In raft
    if let Pos::Lillipad(_lilly) = player.pos {
        true
    }
    else {
        false
    }
}

// The lobby's outfit switchers: a player standing on one takes its skin (and it goes); now and then a new one appears
// on a free tile with a skin nobody has.
fn tick_outfit_switchers(frame_id : u32, switchers : &mut [Option<OutfitSwitcher>; MAX_OUTFIT_SWITCHERS], player_states : &mut PlayerIdMap<PlayerState>, events : &mut Vec<Event>) {
    for id in player_states.valid_ids() {
        let player = player_states.get_mut(id).unwrap();
        let (Pos::Coord(pos), MoveState::Stationary) = (player.pos, player.move_state) else {
            continue;
        };
        for i in 0..MAX_OUTFIT_SWITCHERS {
            if let Some(switcher) = switchers[i] {
                if switcher.pos == pos {
                    player.skin = switcher.skin;
                    switchers[i] = None;
                    events.push(Event::SkinChanged { player : id, skin : switcher.skin });
                }
            }
        }
    }

    let Some(free) = first_free(switchers) else {
        return;
    };
    if player_states.count_populated() == 0 {
        return;
    }
    let rand = FroggyRand::from_hash((frame_id, "outfit_switcher"));
    if rand.gen_unit("spawn") >= OUTFIT_SWITCHER_SPAWN_CHANCE {
        return;
    }

    let mut tiles = Vec::new();
    for x in OUTFIT_SWITCHER_X.0..OUTFIT_SWITCHER_X.1 {
        for y in OUTFIT_SWITCHER_Y.0..OUTFIT_SWITCHER_Y.1 {
            let pos = CoordPos::new(x, y);
            if !tile_taken(pos, switchers, player_states) {
                tiles.push(pos);
            }
        }
    }
    let skins = skins_free(player_states, switchers);
    if tiles.is_empty() || skins.is_empty() {
        return;
    }
    switchers[free] = Some(OutfitSwitcher {
        pos : *rand.choose("pos", &tiles),
        skin : *rand.choose("skin", &skins),
    });
}

fn first_free(switchers : &[Option<OutfitSwitcher>; MAX_OUTFIT_SWITCHERS]) -> Option<usize> {
    for i in 0..MAX_OUTFIT_SWITCHERS {
        if switchers[i].is_none() {
            return Some(i);
        }
    }
    None
}

fn tile_taken(pos : CoordPos, switchers : &[Option<OutfitSwitcher>; MAX_OUTFIT_SWITCHERS], player_states : &PlayerIdMap<PlayerState>) -> bool {
    for switcher in switchers.iter() {
        if let Some(switcher) = switcher {
            if switcher.pos == pos {
                return true;
            }
        }
    }
    for (_, player) in player_states.iter() {
        if player.pos == Pos::Coord(pos) {
            return true;
        }
        if let MoveState::Moving(moving) = &player.move_state {
            if moving.target == Pos::Coord(pos) {
                return true;
            }
        }
    }
    false
}

// The skins no player has and no switcher offers.
pub fn skins_free(player_states : &PlayerIdMap<PlayerState>, switchers : &[Option<OutfitSwitcher>; MAX_OUTFIT_SWITCHERS]) -> Vec<PlayerSkin> {
    let mut skins = Vec::with_capacity(ALL_SKINS.len());
    for skin in ALL_SKINS {
        let mut taken = false;
        for (_, player) in player_states.iter() {
            if player.skin == skin {
                taken = true;
            }
        }
        for switcher in switchers.iter() {
            if let Some(switcher) = switcher {
                if switcher.skin == skin {
                    taken = true;
                }
            }
        }
        if !taken {
            skins.push(skin);
        }
    }
    skins
}

// The first player still playing, if any: a round's winner once it's down to one.
fn first_playing(player_states : &PlayerIdMap<PlayerState>) -> Option<PlayerId> {
    for (id, player) in player_states.iter() {
        if player.play == PlayState::Playing {
            return Some(id);
        }
    }
    None
}

// @Dedup
fn dan_lerp(x0 : f32, x : f32, k : f32) -> f32 {
    (x0 * (k-1.0) + x) / k
}

#[cfg(test)]
mod tests;
