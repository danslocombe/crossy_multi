use std::fmt::Display;

use num_derive::FromPrimitive;
use serde::{Deserialize, Serialize};
use crate::math::V2;
use crate::player_id_map::PlayerIdMap;
use crate::crossy_ruleset::{RulesState, GameConfig};

use crate::player::*;
use crate::events::{DeathCause, Event};
use crate::skin::PlayerSkin;
use froggy_rand::FroggyRand;

#[derive(Serialize, Deserialize, Debug, Copy, Clone, PartialEq, Eq)]
pub enum Pos {
    Coord(CoordPos),
    Lillipad(LillipadId),
    Absolute(V2)
}

impl Pos {
    pub fn new_coord(x: i32, y: i32) -> Self {
        Pos::Coord(CoordPos { x, y })
    }

    pub fn get_coord(self) -> CoordPos {
        match self {
            Pos::Coord(p) => p,
            _ => panic!("Tried to get as coordpos"),
        }
    }

    pub fn get_abs(self) -> V2 {
        match self {
            Pos::Absolute(p) => p,
            _ => panic!("Tried to get as v2"),
        }
    }

    pub fn get_y_grid(self) -> i32 {
        match self {
            Pos::Coord(coord) => coord.y,
            Pos::Lillipad(lilly) => lilly.y,
            Pos::Absolute(_) => panic!("Tried to get y as grid for absolute position"),
        }
    }
}

#[derive(Default, Serialize, Deserialize, Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CoordPos {
    pub x: i32,
    pub y: i32,
}

impl CoordPos {
    pub fn new(x: i32, y: i32) -> Self {
        Self {
            x,
            y
        }
    }

    #[must_use]
    pub fn to_precise(self) -> PreciseCoords {
        PreciseCoords {
            x: self.x as f64,
            y: self.y,
        }
    }

    #[must_use]
    pub fn apply_input(&self, input: Input) -> Self {
        match input {
            Input::Up => CoordPos {
                x: self.x,
                y: self.y - 1,
            },
            Input::Down => CoordPos {
                x: self.x,
                y: self.y + 1,
            },
            Input::Left => CoordPos {
                x: self.x - 1,
                y: self.y,
            },
            Input::Right => CoordPos {
                x: self.x + 1,
                y: self.y,
            },
            _  => *self,
        }
    }

    #[must_use]
    pub fn delta_to_input(self, other: Self) -> Option<Input> {
        if self.x == other.x {
            if self.y == other.y - 1 {
                return Some(Input::Up);
            }
            if self.y == other.y + 1 {
                return Some(Input::Down);
            }

            if self.y == other.y {
                return Some(Input::None);
            }
        }

        if self.y == other.y {
            if self.x == other.x + 1 {
                return Some(Input::Right);
            }
            if self.x == other.x - 1 {
                return Some(Input::Left);
            }
        }

        return None;
        //panic!("Tried to compute input from two coords not adjacent")
    }
}

impl std::hash::Hash for CoordPos {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        // @TODO 
        let z = self.x + 256*self.y;
        z.hash(state);
    }
}

impl Display for CoordPos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "({}, {})", self.x, self.y)
    }
}

#[derive(Debug, Copy, Clone, PartialEq)]
pub struct PreciseCoords {
    pub x : f64,
    pub y : i32,
}

impl PreciseCoords {
    pub fn to_coords(self) -> CoordPos {
        CoordPos {
            x: self.x.round() as i32,
            y: self.y,
        }
    }

    pub fn apply_input(&self, input: Input) -> Self {
        match input {
            Input::Up => Self {
                x: self.x,
                y: self.y - 1,
            },
            Input::Down => Self {
                x: self.x,
                y: self.y + 1,
            },
            Input::Left => Self {
                x: self.x - 1.0,
                y: self.y,
            },
            Input::Right => Self {
                x: self.x + 1.0,
                y: self.y,
            },
            _ => *self,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, FromPrimitive)]
pub struct PlayerId(pub u8);

#[derive(Serialize, Deserialize, Debug, Copy, Clone, PartialEq, Eq)]
pub struct LillipadId
{
    pub id : u8,
    pub y : i32,
    pub round_id : u8,
}

#[derive(Serialize, Deserialize, Debug, Copy, Clone, PartialEq, Eq, FromPrimitive, ToPrimitive)]
#[repr(i32)]
pub enum Input {
    None = 0,
    Up = 1,
    Left = 2,
    Right = 3,
    Down = 4,
}

impl Input {
    pub fn invert(self) -> Self {
        match self {
            Input::None => Input::None,
            Input::Up => Input::Down,
            Input::Down => Input::Up,
            Input::Left => Input::Right,
            Input::Right => Input::Left,
        }
    }

    pub fn orthogonal(self) -> Self {
        match self {
            Input::None => Input::None,
            Input::Up => Input::Left,
            Input::Down => Input::Right,
            Input::Left => Input::Down,
            Input::Right => Input::Up,
        }
    }
}

pub const ALL_INPUTS : [Input; 4] = [
    Input::Up,
    Input::Left,
    Input::Right,
    Input::Down,
];

// A player asking to join the game, with the id the layer above gives them (their owner), and whether a bot drives
// them.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Join {
    pub player: PlayerId,
    pub bot: bool,
}

// What a frame's simulation is given: each player's input (by id), and the players joining and leaving the game this
// frame. Joining and leaving happen before anyone moves, so a joining press moves the new player on the same frame.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct PlayerInputs {
    pub inputs: Vec<Input>,
    pub joins: Vec<Join>,
    pub leaves: Vec<PlayerId>,
}

impl Default for PlayerInputs {
    fn default() -> Self {
        PlayerInputs {
            inputs: Vec::with_capacity(8),
            joins: Vec::new(),
            leaves: Vec::new(),
        }
    }
}

impl PlayerInputs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, id: PlayerId, input: Input) -> bool {
        let index = id.0 as usize;
        if (index >= self.inputs.len())
        {
            self.inputs.resize(index + 1, Input::None);
        }

        let changed = self.inputs[index] != input;
        self.inputs[index] = input;
        changed
    }

    pub fn get(&self, id: PlayerId) -> Input {
        let index = id.0 as usize;
        if index < self.inputs.len()
        {
            self.inputs[index]
        }
        else
        {
            Input::None
        }
    }

    pub fn player_count(&self) -> usize {
        self.inputs.len()
    }
}

// The simulation runs at a fixed rate: GameState::simulate is one tick. All simulation timings are in ticks.
pub const TICKS_PER_SECOND : u32 = 60;

// Players joining the game appear on a free tile of this square of the lobby (x and y from MIN to MAX - 1).
const JOIN_SPAWN_MIN : i32 = 7;
const JOIN_SPAWN_MAX : i32 = 12;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GameState {
    // Ticks simulated since the game started: the simulation's clock. Lasts over two years at 60 a second.
    pub frame_id : u32,

    pub player_states: PlayerIdMap<PlayerState>,
    pub rules_state : RulesState,
    pub player_inputs: PlayerInputs,
    // The active block regions around the screen (blocks.rs); dropped when offscreen.
    pub blocks : crate::blocks::ActiveBlockRegions,
}

impl GameState {
    pub fn new(config : GameConfig) -> Self {
        GameState {
            frame_id: 0,
            player_states: PlayerIdMap::new(),
            rules_state: RulesState::new(config),
            player_inputs: PlayerInputs::new(),
            blocks : crate::blocks::ActiveBlockRegions::new(),
        }
    }

    pub fn get_player(&self, id: PlayerId) -> Option<&PlayerState> {
        self.player_states.get(id)
    }

    // In the game and in the current round (PlayState::Playing).
    pub fn is_playing(&self, id: PlayerId) -> bool {
        match self.player_states.get(id) {
            Some(player) => player.play == PlayState::Playing,
            None => false,
        }
    }

    pub fn get_player_mut(&mut self, id: PlayerId) -> Option<&mut PlayerState> {
        self.player_states.get_mut(id)
    }

    pub fn set_player_state(&mut self, id: PlayerId, state: PlayerState) {
        self.player_states.set(id, state);
    }

    pub fn get_player_count(&self) -> usize {
        self.player_states.count_populated()
    }

    pub fn get_valid_player_states(&self) -> Vec<PlayerState> {
        self.player_states.get_populated()
    }

    pub fn get_rule_state(&self) -> &RulesState {
        &self.rules_state
    }

    pub fn get_round_id(&self) -> u8 {
        self.rules_state.fst.get_round_id()
    }

    // A player in the game from the start, at pos (building a start state: during a game, players join through
    // PlayerInputs::joins).
    #[must_use]
    pub fn add_player(&self, id: PlayerId, pos: Pos) -> Self {
        let mut new = self.clone();
        let player = new.new_player(id, pos, false);
        new.set_player_state(id, player);
        new
    }

    // A player joining: a skin nobody has (and no outfit switcher offers), picked with randomness from the frame
    // and their id.
    fn new_player(&self, id : PlayerId, pos : Pos, bot : bool) -> PlayerState {
        let rand = FroggyRand::from_hash((self.frame_id, id.0));
        let mut switchers = [None; crate::crossy_ruleset::MAX_OUTFIT_SWITCHERS];
        if let crate::crossy_ruleset::CrossyRulesetFST::Lobby { switchers : lobby_switchers, .. } = &self.rules_state.fst {
            switchers = *lobby_switchers;
        }
        let skins = crate::crossy_ruleset::skins_free(&self.player_states, &switchers);
        let mut player = PlayerState::new(id, pos);
        player.skin = if skins.is_empty() { PlayerSkin::Frog } else { *rand.choose("skin", &skins) };
        player.bot = bot;
        player.play = self.rules_state.fst.joiner_play();
        player
    }

    #[must_use]
    pub fn remove_player(&self, id: PlayerId) -> Self {
        let mut new = self.clone();
        new.player_states.remove(id);
        new
    }

    #[must_use]
    pub fn simulate(&self, input: Option<PlayerInputs>, map : &crate::map::Map) -> Self {
        let mut events = Vec::new();
        self.simulate_events(input, map, &mut events)
    }

    // simulate, adding what happened to events (events.rs).
    #[must_use]
    pub fn simulate_events(&self, input: Option<PlayerInputs>, map : &crate::map::Map, events : &mut Vec<Event>) -> Self {
        let mut new = self.clone();
        new.simulate_mut(input, map, events);
        new
    }

    fn simulate_mut(&mut self, player_inputs: Option<PlayerInputs>, map : &crate::map::Map, events : &mut Vec<Event>) {
        self.frame_id += 1;

        // Blocks: sync the active regions to the simulation's screen/round, then advance blocks already moving
        // before players step (a push started this tick isn't shortened by this tick).
        self.blocks.sync_to_band(map, &self.rules_state);
        self.blocks.tick_moving(map, &self.rules_state, events);

        self.player_inputs = player_inputs.unwrap_or_default();
        self.join_and_leave(events);

        for id in self.player_states.valid_ids() {
            if self.player_states.get(id).unwrap().play != PlayState::Playing || !self.rules_state.fst.players_can_move() {
                continue;
            }

            let player_input = self.player_inputs.get(id);

            // We can safely unwrap as we are iterating over valid_ids()
            let (stepped, push, block_push, start) = self.player_states.get(id).unwrap().step(&self.step_context(), player_input, map);
            self.set_player_state(id, stepped);
            if let MoveState::Moving(moving) = &stepped.move_state {
                match start {
                    MoveStart::Hop => events.push(Event::Hop { player : id, from : stepped.pos, to : moving.target, pushing : moving.push_info.pushing }),
                    MoveStart::Slide => events.push(Event::Slide { player : id, from : stepped.pos, to : moving.target }),
                    MoveStart::Nothing => {},
                }
            }

            if let Some(block_push) = block_push {
                if let Some(from) = self.blocks.start_push(block_push.id, block_push.destination) {
                    events.push(Event::BlockPushed { block : block_push.id, by : block_push.by, from, to : block_push.destination });

                    if let Some(pushed) = block_push.pushed_player {
                        let before = *self.get_player(pushed.player).unwrap();
                        if before.play == PlayState::Playing {
                            match pushed.outcome {
                                crate::blocks::PushedPlayerOutcome::Crush => {
                                    let mut dead = before;
                                    dead.play = PlayState::Out;
                                    self.set_player_state(pushed.player, dead);
                                    events.push(Event::Death { player : pushed.player, cause : DeathCause::Crushed });
                                }
                                crate::blocks::PushedPlayerOutcome::Push(target) => {
                                    let mut pushed_state = before;
                                    let mut push_info = PushInfo::empty_at_frame(self.frame_id);
                                    push_info.pushed_by = Some(block_push.by);
                                    let mut moving = MovingState::with_push(Pos::Coord(target), push_info);
                                    moving.remaining_ticks = PUSHED_MOVE_TICKS;
                                    pushed_state.move_state = MoveState::Moving(moving);
                                    self.set_player_state(pushed.player, pushed_state);
                                    events.push(Event::Pushed {
                                        player : pushed.player,
                                        by : block_push.by,
                                        from : before.pos,
                                        to : Pos::Coord(target),
                                    });
                                }
                            }
                        }
                    }
                }
            }

            if let Some(push) = push {
                let before = *self.get_player(push.id).unwrap();
                let pushed = before.push(&push, &self.step_context(), map);
                self.set_player_state(push.id, pushed);
                if let MoveState::Moving(moving) = &pushed.move_state {
                    if pushed.move_state != before.move_state {
                        events.push(Event::Pushed { player : push.id, by : push.pushed_by, from : pushed.pos, to : moving.target });
                    }
                }
            }
        }

        self.rules_state = self.rules_state.tick(self.frame_id, &mut self.player_states, map, &self.blocks, events);

        // A round change can change the round id or the screen band: sync the new round's regions (and drop old).
        self.blocks.sync_to_band(map, &self.rules_state);
    }

    fn join_and_leave(&mut self, events : &mut Vec<Event>) {
        for i in 0..self.player_inputs.leaves.len() {
            let id = self.player_inputs.leaves[i];
            if !self.player_states.contains(id) {
                continue;
            }
            self.player_states.remove(id);
            events.push(Event::Left { player : id });
        }

        // Joins on the same frame go in an order nobody can win by: a hash of the frame and their id. Everything a
        // join decides (whether there's room, the skin, where they appear) comes from the state on its frame, so
        // once that frame is committed it's final: a networked client shows a new player only then.
        let mut order = Vec::new();
        for i in 0..self.player_inputs.joins.len() {
            let id = self.player_inputs.joins[i].player;
            order.push((FroggyRand::from_hash((self.frame_id, id.0)).gen("join_order"), i));
        }
        order.sort();

        for (_, i) in order {
            let join = self.player_inputs.joins[i];
            // A full game turns joiners away.
            if self.player_states.contains(join.player) || self.player_states.is_full() {
                continue;
            }
            let pos = Pos::Coord(self.spawn_position(join.player));
            let player = self.new_player(join.player, pos, join.bot);
            self.set_player_state(join.player, player);
            events.push(Event::Joined { player : join.player });
        }
    }

    // Where a joining player appears: a free tile of the lobby's spawn square, picked with randomness from the frame
    // and their id. (In a round they're out of it until the next, which puts them on the race's start line.)
    fn spawn_position(&self, id : PlayerId) -> CoordPos {
        let mut options = Vec::with_capacity(((JOIN_SPAWN_MAX - JOIN_SPAWN_MIN) * (JOIN_SPAWN_MAX - JOIN_SPAWN_MIN)) as usize);
        for x in JOIN_SPAWN_MIN..JOIN_SPAWN_MAX {
            for y in JOIN_SPAWN_MIN..JOIN_SPAWN_MAX {
                let pos = CoordPos::new(x, y);
                if !self.tile_taken(Pos::Coord(pos)) {
                    options.push(pos);
                }
            }
        }
        if options.is_empty() {
            return CoordPos::new(9, JOIN_SPAWN_MIN);
        }
        let rand = FroggyRand::from_hash((self.frame_id, id.0));
        *rand.choose("spawn", &options)
    }

    fn tile_taken(&self, pos : Pos) -> bool {
        if let Pos::Coord(coord) = pos {
            if self.blocks.block_id_at(coord).is_some() {
                return true;
            }
        }
        for (_, player) in self.player_states.iter() {
            if player.pos == pos {
                return true;
            }
            if let MoveState::Moving(moving) = &player.move_state {
                if moving.target == pos {
                    return true;
                }
            }
        }
        false
    }

    // What a player's step reads from this state: its time, rules, players and blocks.
    pub fn step_context(&self) -> StepContext<'_> {
        StepContext {
            frame_id : self.frame_id,
            rules_state : &self.rules_state,
            player_states : &self.player_states,
            blocks : &self.blocks,
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Map;

    // The lobby's map, generated as Sim would for the start of a game. The tests' players stand on its open
    // ground (x 2 to 17, y 4 to 13).
    fn test_map() -> Map {
        let mut map = Map::new(0);
        map.generate_ahead(0, 0);
        map
    }

    fn assert_pushes(state : &GameState, pusher : PlayerId, pushed : PlayerId) {
        match state.get_player(pusher).unwrap().move_state {
            MoveState::Moving(moving_state) => assert_eq!(moving_state.push_info.pushing, Some(pushed)),
            MoveState::Stationary => panic!("{:?} not moving", pusher),
        }
        match state.get_player(pushed).unwrap().move_state {
            MoveState::Moving(moving_state) => assert_eq!(moving_state.push_info.pushed_by, Some(pusher)),
            MoveState::Stationary => panic!("{:?} not pushed", pushed),
        }
    }

    fn make_gamestate(states : Vec<PlayerState>) -> GameState {
        let player_states = PlayerIdMap::from_definition(states.into_iter().map(|x| (x.id, x)).collect());
        GameState {
            frame_id : 0,
            player_states,
            player_inputs: PlayerInputs::default(),
            rules_state : RulesState::new(Default::default()),
            blocks : crate::blocks::ActiveBlockRegions::new(),
        }
    }


    #[test]
    fn move_success() {
        let players = vec![
            PlayerState {
                id : PlayerId(0),
                move_state : MoveState::Stationary,
                move_cooldown : 0,
                skin : PlayerSkin::Frog,
                bot : false,
                pos : Pos::new_coord(5, 6),
                play : PlayState::Playing,
                wins : 0,
                facing : Input::Up,
                score : 0,
                minigame : MinigameState::None,
            }
        ];

        let mut inputs = PlayerInputs::default();
        inputs.set(PlayerId(0), Input::Down);

        let world = make_gamestate(players);
        let map = test_map();
        let new = world.simulate(Some(inputs), &map);

        let new_player = new.get_player(PlayerId(0)).unwrap();
        match &new_player.move_state {
            MoveState::Moving(state) => {
                assert_eq!(state.target, Pos::new_coord(5, 7));
                assert_eq!(state.remaining_ticks, MOVE_TICKS);
            }
            _ => panic!("Not moving"),
        }
    }

    #[test]
    fn move_not_blocked()
    {
        let players = vec![
            PlayerState {
                id : PlayerId(0),
                move_state : MoveState::Stationary,
                move_cooldown : 0,
                skin : PlayerSkin::Frog,
                bot : false,
                pos : Pos::new_coord(5, 6),
                play : PlayState::Playing,
                wins : 0,
                facing : Input::Up,
                score : 0,
                minigame : MinigameState::None,
            },
            PlayerState {
                id : PlayerId(1),
                move_state : MoveState::Stationary,
                move_cooldown : 0,
                skin : PlayerSkin::Frog,
                bot : false,
                pos : Pos::new_coord(6, 6),
                play : PlayState::Playing,
                wins : 0,
                facing : Input::Up,
                score : 0,
                minigame : MinigameState::None,
            },
        ];

        let mut inputs = PlayerInputs::default();
        inputs.set(PlayerId(0), Input::Down);

        let world = make_gamestate(players);
        let map = test_map();
        let new = world.simulate(Some(inputs), &map);

        let new_player = new.get_player(PlayerId(0)).unwrap();
        match &new_player.move_state {
            MoveState::Moving(state) => {
                assert_eq!(state.target, Pos::new_coord(5, 7));
                assert_eq!(state.remaining_ticks, MOVE_TICKS);
            }
            _ => panic!("Not moving"),
        }
    }

    #[test]
    // Hopping into a player who has only just started hopping away pushes them.
    fn move_into_moving_player_pushes()
    {
        let players = vec![
            PlayerState {
                id : PlayerId(0),
                move_state : MoveState::Stationary,
                move_cooldown : 0,
                skin : PlayerSkin::Frog,
                bot : false,
                pos : Pos::new_coord(5, 6),
                play : PlayState::Playing,
                wins : 0,
                facing : Input::Up,
                score : 0,
                minigame : MinigameState::None,
            },
            PlayerState {
                id : PlayerId(1),
                move_state : MoveState::Moving(MovingState::new(1, Pos::new_coord(6, 7))),
                move_cooldown : 0,
                skin : PlayerSkin::Frog,
                bot : false,
                pos : Pos::new_coord(5, 7),
                play : PlayState::Playing,
                wins : 0,
                facing : Input::Up,
                score : 0,
                minigame : MinigameState::None,
            },
        ];

        let mut inputs = PlayerInputs::default();
        inputs.set(PlayerId(0), Input::Down);

        let world = make_gamestate(players);
        let map = test_map();
        let new = world.simulate(Some(inputs), &map);

        assert_pushes(&new, PlayerId(0), PlayerId(1));
    }

    #[test]
    // Hopping to where another player is hopping to pushes them on.
    fn move_to_same_target_pushes()
    {
        let players = vec![
            PlayerState {
                id : PlayerId(0),
                move_state : MoveState::Stationary,
                move_cooldown : 0,
                skin : PlayerSkin::Frog,
                bot : false,
                pos : Pos::new_coord(5, 6),
                play : PlayState::Playing,
                wins : 0,
                facing : Input::Up,
                score : 0,
                minigame : MinigameState::None,
            },
            PlayerState {
                id : PlayerId(1),
                move_state : MoveState::Moving(MovingState::new(1, Pos::new_coord(5, 7))),
                move_cooldown : 0,
                skin : PlayerSkin::Frog,
                bot : false,
                pos : Pos::new_coord(6, 7),
                play : PlayState::Playing,
                wins : 0,
                facing : Input::Up,
                score : 0,
                minigame : MinigameState::None,
            },
        ];

        let mut inputs = PlayerInputs::default();
        inputs.set(PlayerId(0), Input::Down);

        let world = make_gamestate(players);
        let map = test_map();
        let new = world.simulate(Some(inputs), &map);

        assert_pushes(&new, PlayerId(0), PlayerId(1));
    }

    fn join(player : u8) -> Join {
        Join { player : PlayerId(player), bot : false }
    }

    fn in_spawn_square(pos : Pos) -> bool {
        let Pos::Coord(c) = pos else {
            return false;
        };
        c.x >= JOIN_SPAWN_MIN && c.x < JOIN_SPAWN_MAX && c.y >= JOIN_SPAWN_MIN && c.y < JOIN_SPAWN_MAX
    }

    #[test]
    // Joining players appear in the lobby's spawn square, never on top of anyone, each with a skin nobody else has;
    // joining again changes nothing; leaving removes them.
    fn players_join_and_leave_through_inputs() {
        let map = test_map();
        let mut state = make_gamestate(vec![]);

        let mut inputs = PlayerInputs::default();
        inputs.joins = vec![join(0), join(17)];
        state = state.simulate(Some(inputs), &map);
        let a = *state.get_player(PlayerId(0)).unwrap();
        let b = *state.get_player(PlayerId(17)).unwrap();
        assert!(in_spawn_square(a.pos) && in_spawn_square(b.pos));
        assert_ne!(a.pos, b.pos);
        assert_ne!(a.skin, b.skin);

        let mut inputs = PlayerInputs::default();
        inputs.joins = vec![join(0), join(1)];
        state = state.simulate(Some(inputs), &map);
        assert_eq!(*state.get_player(PlayerId(0)).unwrap(), a);
        let c = *state.get_player(PlayerId(1)).unwrap();
        assert_ne!(c.skin, a.skin);
        assert_ne!(c.skin, b.skin);

        let mut inputs = PlayerInputs::default();
        inputs.leaves = vec![PlayerId(17)];
        state = state.simulate(Some(inputs), &map);
        assert!(state.get_player(PlayerId(17)).is_none());
        assert_eq!(state.get_player_count(), 2);
    }

    #[test]
    // Joins and leaves are events; a full game turns joiners away (no event).
    fn joins_past_max_players_are_refused() {
        let map = test_map();
        let mut state = make_gamestate(vec![]);
        let mut inputs = PlayerInputs::default();
        for i in 0..(crate::player_id_map::MAX_PLAYERS as u8 + 2) {
            inputs.joins.push(join(i * 3));
        }
        let mut events = Vec::new();
        state = state.simulate_events(Some(inputs), &map, &mut events);
        assert_eq!(state.get_player_count(), crate::player_id_map::MAX_PLAYERS);
        let mut joined = 0;
        for event in events.iter() {
            if let Event::Joined { .. } = event {
                joined += 1;
            }
        }
        assert_eq!(joined, crate::player_id_map::MAX_PLAYERS);

        let mut inputs = PlayerInputs::default();
        inputs.leaves = vec![state.player_states.valid_ids()[0]];
        let mut events = Vec::new();
        state = state.simulate_events(Some(inputs), &map, &mut events);
        assert!(matches!(events[0], Event::Left { .. }));
    }

    #[test]
    // A player leaving mid-round stops counting as alive, so the round ends when it should.
    fn leaving_mid_round_takes_the_player_out_of_it() {
        let mut config = GameConfig::default();
        config.bypass_lobby = true;
        let mut state = GameState::new(config);
        for i in 0..3 {
            state = state.add_player(PlayerId(i), Pos::new_coord(5 + i as i32 * 2, 12));
        }
        let mut sim = crate::sim::Sim::new(state, Map::new("leave_test"));
        while !matches!(sim.state.rules_state.fst, crate::crossy_ruleset::CrossyRulesetFST::Round(_)) {
            sim.tick(PlayerInputs::default());
        }
        assert_eq!(sim.state.get_player(PlayerId(2)).unwrap().play, PlayState::Playing);

        let mut inputs = PlayerInputs::default();
        inputs.leaves = vec![PlayerId(2)];
        sim.tick(inputs);
        assert!(sim.state.get_player(PlayerId(2)).is_none());
        assert!(matches!(sim.state.rules_state.fst, crate::crossy_ruleset::CrossyRulesetFST::Round(_)));

        // With one of the two left gone too, the round can't go on.
        let mut inputs = PlayerInputs::default();
        inputs.leaves = vec![PlayerId(1)];
        sim.tick(inputs);
        assert!(!matches!(sim.state.rules_state.fst, crate::crossy_ruleset::CrossyRulesetFST::Round(_)));
    }
}
