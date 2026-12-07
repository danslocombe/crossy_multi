use serde::{Deserialize, Serialize};
use crate::crossy_ruleset::{CrossyRulesetFST, RulesState, AliveState};
use crate::player_id_map::PlayerIdMap;
use crate::map::Map;
use crate::game::*;


#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct PlayerState {
    pub id: PlayerId,

    pub move_state: MoveState,
    pub move_cooldown: u32,

    pub pos: Pos,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy, Debug, PartialOrd, Ord)]
pub struct PushInfo {
    pub push_start_frame_id : u32,
    pub pushed_by : Option<PlayerId>,
    pub pushing : Option<PlayerId>,
}

impl PushInfo {
    pub fn empty_at_frame(frame_id : u32) -> Self {
        Self {
            push_start_frame_id: frame_id,
            pushed_by: None,
            pushing: None,
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq, Clone, Copy, Debug)]
pub struct MovingState
{
    pub remaining_us : u32,
    pub target : Pos,
    pub push_info : PushInfo,
}

impl MovingState {
    pub fn new(frame_id : u32, target : Pos) -> MovingState {
        MovingState {
            remaining_us : MOVE_DUR,
            push_info : PushInfo::empty_at_frame(frame_id),
            target,
        }
    }

    pub fn with_push(target : Pos, push_info : PushInfo) -> MovingState {
        MovingState {
            remaining_us : MOVE_DUR,
            target,
            push_info,
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq, Clone, Copy, Debug)]
pub enum MoveState {
    Stationary,
    Moving(MovingState),
}

#[derive(Debug, Clone, Copy)]
pub struct Push {
    pub id : PlayerId,
    pub pushed_by : PlayerId,
    pub dir : Input,
}

enum TryMovePlayerState {
    Blocked,
    MoveUnimpeded,
    MoveWithPush,
}

// In us
// In original game move cd is 7 frames
//pub const MOVE_COOLDOWN_MAX: u32 = 150_000;
//pub const MOVE_COOLDOWN_MAX: u32 = 7 * (1_000_000 / 60);
pub const MOVE_COOLDOWN_MAX: u32 = 1;
pub const MOVE_DUR: u32 = 7 * (1_000_000 / 60);

// What a player's step reads besides the player: the tick's time, the rules and every player (the player stepping is
// skipped by id). GameState::simulate makes one from itself each tick; a bot makes them for future ticks, with the
// other players as they are now.
pub struct StepContext<'a> {
    pub time_us : u32,
    pub frame_id : u32,
    pub rules_state : &'a RulesState,
    pub player_states : &'a PlayerIdMap<PlayerState>,
}

impl<'a> StepContext<'a> {
    pub fn round_id(&self) -> u8 {
        self.rules_state.fst.get_round_id()
    }

    pub fn space_occupied_with_player(&self, pos : Pos, ignore_id : Option<PlayerId>) -> bool {
        for (id, player) in self.player_states.iter() {
            if Some(id) == ignore_id {
                continue;
            }

            if player.pos == pos {
                return true;
            }

            if let MoveState::Moving(moving_state) = &player.move_state {
                if moving_state.target == pos {
                    return true;
                }
            }
        }

        false
    }

    pub fn can_push(&self, id : PlayerId, dir : Input, map : &Map) -> bool {
        let player = self.player_states.get(id).unwrap();

        match map.try_apply_input(self.time_us, self.rules_state, &player.pos, dir)
        {
            Some(new_pos) => {
                !self.space_occupied_with_player(new_pos, Some(id))
            }
            _ => false,
        }
    }
}

// The way a player keeps sliding after a hop from `from` lands on `to`: the hop's direction if `to` is on ice (only
// hops from tile to tile slide), None if they stop there. They slide on if that move isn't blocked.
pub fn ice_slide_input(map : &Map, round_id : u8, from : Pos, to : Pos) -> Option<Input> {
    if let crate::map::RowType::IcyRow { .. } = map.get_row(round_id, to.get_y_grid()).row_type {
        if let (Pos::Coord(from_coord), Pos::Coord(to_coord)) = (from, to) {
            if let Some(sliding_input) = to_coord.delta_to_input(from_coord) {
                if sliding_input != Input::None {
                    return Some(sliding_input);
                }
            }
        }
    }

    None
}

impl PlayerState {
    pub fn can_move(&self) -> bool {
        if let MoveState::Stationary = self.move_state {
            self.move_cooldown == 0
        } else {
            false
        }
    }

    // One tick for this player: finish or carry on a hop (sliding on along ice), then start a new one if it can and
    // there's an input. Returns the player after the tick and the push their move makes, if any (at most one: a push
    // is blocked if anything is behind the player pushed).
    pub fn step(&self, ctx : &StepContext, input : Input, dt_us : u32, map : &Map) -> (Self, Option<Push>) {
        let mut new = *self;
        let mut push = None;
        match new.move_state {
            MoveState::Stationary => {
                new.move_cooldown = new.move_cooldown.saturating_sub(dt_us);
            }
            MoveState::Moving(moving_state) => {
                match moving_state.remaining_us.checked_sub(dt_us)
                {
                    Some(remaining_us) =>
                    {
                        let mut new_state = moving_state;
                        new_state.remaining_us = remaining_us;
                        new.move_state = MoveState::Moving(new_state);
                    },
                    _ => {
                        // Safe as we know dt_us >= remaining_us from previous
                        // subtraction.
                        let leftover_us = dt_us - moving_state.remaining_us;

                        // In new pos
                        new.pos = moving_state.target;
                        new.move_state = MoveState::Stationary;

                        // rem_ms <= 0 so we add it to the max cooldown
                        new.move_cooldown = MOVE_COOLDOWN_MAX.saturating_sub(leftover_us);

                        // Landed on ice: try and continue sliding
                        if let Some(sliding_input) = ice_slide_input(map, ctx.round_id(), self.pos, moving_state.target) {
                            if let Some((moving_state, slide_push)) = new.try_move(sliding_input, ctx, map) {
                                new.move_state = MoveState::Moving(moving_state);
                                push = slide_push;
                            }
                        }
                    },
                }
            }
        }

        if new.can_move() && input != Input::None {
            if let Some((moving_state, move_push)) = new.try_move(input, ctx, map) {
                new.move_state = MoveState::Moving(moving_state);
                push = move_push;
            }
        }

        (new, push)
    }

    pub fn push(&self, push : &Push, ctx : &StepContext, map : &Map) -> Self {
        let mut current_pos = self.pos.clone();
        if let MoveState::Moving(ms) = &self.move_state {
            if (ms.remaining_us as f32) < MOVE_DUR as f32 * 0.5 {
                current_pos = ms.target.clone();
            }
        }

        let m_new_pos = map.try_apply_input(ctx.time_us, ctx.rules_state, &current_pos, push.dir);

        if let Some(new_pos) = m_new_pos {
            let mut new = self.clone();
            let mut push_info = PushInfo::empty_at_frame(ctx.frame_id);
            push_info.pushed_by = Some(push.pushed_by);

            // @nocheckin testing
            let mut moving_state = MovingState::with_push(new_pos, push_info);
            moving_state.remaining_us = (0.8 * (moving_state.remaining_us as f32)).round() as u32;

            new.move_state = MoveState::Moving(moving_state);
            new
        }
        else {
            self.clone()
        }
    }

    fn try_move(&self, input : Input, ctx : &StepContext, map : &Map) -> Option<(MovingState, Option<Push>)> {
        let mut push_info = PushInfo::empty_at_frame(ctx.frame_id);
        let mut push = None;
        let new_pos = map.try_apply_input(ctx.time_us, ctx.rules_state, &self.pos, input)?;

        for (id, other_player) in ctx.player_states.iter() {
            // Skip over self and players not in game.
            if (id == self.id || ctx.rules_state.fst.get_player_alive(id) != AliveState::Alive)
            {
                continue;
            }

            match self.try_move_player_initial(input, new_pos, other_player, ctx, map) {
                // If we fail to push a player we cant move into a given spot
                TryMovePlayerState::Blocked => return None,
                TryMovePlayerState::MoveUnimpeded => {},
                TryMovePlayerState::MoveWithPush => {
                    push = Some(Push {
                        id : other_player.id,
                        pushed_by : self.id,
                        dir : input,
                    });

                    // Because only one player per spot
                    // We can only push one person
                    push_info = PushInfo {
                        push_start_frame_id : ctx.frame_id,
                        pushed_by: None,
                        pushing: Some(other_player.id),
                    };
                    break;
                }
            }
        }

        Some((MovingState::with_push(new_pos, push_info), push))
    }

    fn try_move_player_initial(
        &self,
        dir : Input,
        candidate_pos : Pos,
        other : &PlayerState,
        ctx : &StepContext,
        map : &Map) -> TryMovePlayerState
    {
        if other.pos == candidate_pos {
            // Try to move into some other player
            if let MoveState::Moving(moving_state) = &other.move_state {
                // Trying to switch positions, not allowed
                if self.pos == moving_state.target {
                    return TryMovePlayerState::Blocked;
                }
                // Other play is moving away, if they have gone far enough, let them go
                if (moving_state.remaining_us as f32) < MOVE_DUR as f32 * 0.5 {
                    return TryMovePlayerState::MoveUnimpeded;
                }
            }

            if (ctx.can_push(other.id, dir, map)) {
                TryMovePlayerState::MoveWithPush
            }
            else {
                TryMovePlayerState::Blocked
            }
        }
        else {
            match &other.move_state {
                MoveState::Moving(moving_state) => {
                    // Moving to a different position than us, don't care as we know they arent moving from where we are headed to.
                    if (moving_state.target != candidate_pos)
                    {
                        TryMovePlayerState::MoveUnimpeded
                    }
                    else
                    {
                        // Moving to same position
                        // Try and push!
                        if (ctx.can_push(other.id, dir, map)) {
                            TryMovePlayerState::MoveWithPush
                        }
                        else {
                            TryMovePlayerState::Blocked
                        }
                    }
                },
                _ => TryMovePlayerState::MoveUnimpeded
            }
        }
    }

    pub fn is_being_pushed(&self) -> bool {
        match (&self.move_state) {
            MoveState::Moving(s) if s.push_info.pushed_by.is_some() => {
                true
            },
            _ => false,
        }
    }

    pub fn is_being_pushed_by(&self, player : PlayerId) -> bool {
        match (&self.move_state) {
            MoveState::Moving(s) if s.push_info.pushed_by == Some(player) => {
                true
            },
            _ => false,
        }
    }

    pub fn reset_to_pos(&mut self, pos : Pos) {
        self.pos = pos;
        self.move_state = MoveState::Stationary;
        self.move_cooldown = MOVE_COOLDOWN_MAX;
    }
}

// Simple representation to convert to json
#[derive(Debug, Default, Serialize)]
pub struct PlayerStatePublic
{
    pub id : u8,
    pub x : f64,
    pub y : i32,

    pub moving : bool,
    pub t_x : f64,
    pub t_y : i32,
    pub remaining_move_dur : u32, 
    pub move_cooldown: u32,

    pub pushing : i32,
    pub pushed_by : i32,
}

impl PlayerState {
    pub fn to_public(&self, _round_id : u8, time_us : u32, map : &Map, ruleset_fst: &CrossyRulesetFST) -> PlayerStatePublic {
        let mut player_state_public = PlayerStatePublic::default();

        player_state_public.id = self.id.0;

        let PreciseCoords{x, y} = map.realise_pos(time_us, &self.pos, ruleset_fst);
        player_state_public.x = x;
        player_state_public.y = y;
        
        if let MoveState::Moving(ms) = &self.move_state {
            let PreciseCoords{x: t_x, y: t_y} = map.realise_pos(time_us, &ms.target, ruleset_fst);
            player_state_public.moving = true;
            player_state_public.t_x = t_x;
            player_state_public.t_y = t_y;
            player_state_public.remaining_move_dur = ms.remaining_us;
            player_state_public.pushing = ms.push_info.pushing.map(|x| x.0 as i32).unwrap_or(-1);
            player_state_public.pushed_by = ms.push_info.pushed_by.map(|x| x.0 as i32).unwrap_or(-1);
        }

        player_state_public
    }
}