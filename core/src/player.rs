use serde::{Deserialize, Serialize};
use crate::crossy_ruleset::{CrossyRulesetFST, RulesState};
use crate::player_id_map::PlayerIdMap;
use crate::map::Map;
use crate::game::*;
use crate::skin::PlayerSkin;
use crate::blocks::{ActiveBlockRegions, BlockPush, PushedPlayer, PushedPlayerOutcome, block_push_destination, pushed_player_outcome};


// Everything about one player, for as long as they're in the game: a player who leaves takes it all with them.
// What they are (id, skin, bot), where their body is (pos, move_state, move_cooldown: always valid, in every phase),
// and where they stand in the rules (play, wins: the rules set them when the phase changes).
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct PlayerState {
    pub id: PlayerId,

    pub move_state: MoveState,
    pub move_cooldown: u32,

    pub pos: Pos,

    pub skin: PlayerSkin,

    // Driven by a bot (on whichever machine it joined from).
    pub bot: bool,

    pub play: PlayState,
    // Rounds won this game (0 outside a game).
    pub wins: u8,

    // The way they last hopped (Up to start with).
    pub facing: Input,
    // Points in a minigame (flies: flies eaten, each a tile more tongue); 0 outside one.
    pub score: u16,

    pub minigame: MinigameState,
}

// A player's part in a minigame, for what only that one has (scores are PlayerState::score).
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum MinigameState {
    None,
    Flies(crate::flies::FliesPlayerState),
}

// Whether a player's in the current round. Only Playing players' bodies are on the board: they move, block, push
// and are pushed, keep the screen up and can win; the others are hidden and pass through everything.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayState {
    // Not in this round: joined after it started (or after the lineup for it), or lost the game on the winner
    // screen. In the next lineup.
    Waiting,
    Playing,
    // Knocked out of this round (died). In the next lineup.
    Out,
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
    pub remaining_ticks : u32,
    pub target : Pos,
    pub push_info : PushInfo,
}

impl MovingState {
    pub fn new(frame_id : u32, target : Pos) -> MovingState {
        MovingState {
            remaining_ticks : MOVE_TICKS,
            push_info : PushInfo::empty_at_frame(frame_id),
            target,
        }
    }

    pub fn with_push(target : Pos, push_info : PushInfo) -> MovingState {
        MovingState {
            remaining_ticks : MOVE_TICKS,
            target,
            push_info,
        }
    }

    // A hop's length: being pushed is quicker.
    pub fn duration_ticks(&self) -> u32 {
        if self.push_info.pushed_by.is_some() {
            PUSHED_MOVE_TICKS
        }
        else {
            MOVE_TICKS
        }
    }

    // Over halfway to the target: the player counts as there for pushes, and a player hopping in behind isn't blocked.
    pub fn past_halfway(&self) -> bool {
        self.remaining_ticks * 2 < self.duration_ticks()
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

// What a player's step started: nothing new (standing, or carrying on a hop), a hop by input, or a slide on along
// the ice after landing. For the tick's events (GameState::simulate_events).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveStart {
    Nothing,
    Hop,
    Slide,
}

enum TryMovePlayerState {
    Blocked,
    MoveUnimpeded,
    MoveWithPush,
}

// A hop takes MOVE_TICKS ticks of moving (remaining_ticks counts down to 0) and lands on the tick after, so it's
// MOVE_TICKS + 1 ticks from the input to being able to hop again. Being pushed is a hop of PUSHED_MOVE_TICKS, 4/5 of
// one. MOVE_COOLDOWN_TICKS is the wait after a reset (reset_to_pos); landing counts as one tick of it.
pub const MOVE_COOLDOWN_TICKS: u32 = 1;
pub const MOVE_TICKS: u32 = 7;
pub const PUSHED_MOVE_TICKS: u32 = MOVE_TICKS * 4 / 5;

// What a player's step reads besides the player: the tick, the rules and every player (the player stepping is
// skipped by id). GameState::simulate makes one from itself each tick; a bot makes them for future ticks, with the
// other players as they are now.
pub struct StepContext<'a> {
    pub frame_id : u32,
    pub rules_state : &'a RulesState,
    pub player_states : &'a PlayerIdMap<PlayerState>,
    pub blocks : &'a ActiveBlockRegions,
}

impl<'a> StepContext<'a> {
    pub fn round_id(&self) -> u8 {
        self.rules_state.fst.get_round_id()
    }

    // Whether a player's body is at pos (standing there or hopping there), but ignore_id's. Only Playing players'
    // bodies are on the board: the others are hidden and pass through everything.
    pub fn occupied(&self, pos : Pos, ignore_id : Option<PlayerId>) -> bool {
        if let Pos::Coord(coord) = pos {
            if self.blocks.block_id_at(coord).is_some() {
                return true;
            }
        }
        for (id, player) in self.player_states.iter() {
            if Some(id) == ignore_id || player.play != PlayState::Playing {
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
        self.player_states.get(id).unwrap().push_destination(dir, self, map).is_some()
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
    // A player standing at pos, ready to move, as a frog.
    pub fn new(id : PlayerId, pos : Pos) -> Self {
        Self {
            id,
            pos,
            move_state : MoveState::Stationary,
            move_cooldown : 0,
            skin : PlayerSkin::Frog,
            bot : false,
            play : PlayState::Playing,
            wins : 0,
            facing : Input::Up,
            score : 0,
            minigame : MinigameState::None,
        }
    }

    pub fn can_move(&self) -> bool {
        if let MoveState::Stationary = self.move_state {
            self.move_cooldown == 0
        } else {
            false
        }
    }

    // One tick for this player: finish or carry on a hop (sliding on along ice), then start a new one if it can and
    // there's an input. Returns the player after the tick, the push their move makes, if any (at most one: a push
    // is blocked if anything is behind the player pushed), and what move it started.
    pub fn step(&self, ctx : &StepContext, input : Input, map : &Map) -> (Self, Option<Push>, Option<BlockPush>, MoveStart) {
        let mut new = *self;
        let mut push = None;
        let mut block_push = None;
        let mut start = MoveStart::Nothing;
        match new.move_state {
            MoveState::Stationary => {
                new.move_cooldown = new.move_cooldown.saturating_sub(1);
            }
            MoveState::Moving(moving_state) => {
                match moving_state.remaining_ticks.checked_sub(1)
                {
                    Some(remaining_ticks) =>
                    {
                        let mut new_state = moving_state;
                        new_state.remaining_ticks = remaining_ticks;
                        new.move_state = MoveState::Moving(new_state);
                    },
                    _ => {
                        // In new pos
                        new.pos = moving_state.target;
                        new.move_state = MoveState::Stationary;

                        // This tick counts as one of the cooldown.
                        new.move_cooldown = MOVE_COOLDOWN_TICKS - 1;

                        // Landed on ice: try and continue sliding
                        if let Some(sliding_input) = ice_slide_input(map, ctx.round_id(), self.pos, moving_state.target) {
                            if let Some((moving_state, slide_push, slide_block_push)) = new.try_move(sliding_input, ctx, map) {
                                new.move_state = MoveState::Moving(moving_state);
                                push = slide_push;
                                block_push = slide_block_push;
                                start = MoveStart::Slide;
                            }
                        }
                    },
                }
            }
        }

        if new.can_move() && input != Input::None {
            if let Some((moving_state, move_push, move_block_push)) = new.try_move(input, ctx, map) {
                new.move_state = MoveState::Moving(moving_state);
                push = move_push;
                block_push = move_block_push;
                start = MoveStart::Hop;
            }
        }

        // Flies: coming to a stop (a hop or a yank over) arms the tongue again (it starts growing once it has a target).
        if let MinigameState::Flies(flies_player) = &mut new.minigame {
            if self.move_state != MoveState::Stationary && new.move_state == MoveState::Stationary {
                flies_player.tongue_start = None;
                flies_player.tongue_land_frame = ctx.frame_id;
                flies_player.tongue_spent = false;
                flies_player.retract = None;
                flies_player.yank = None;
            }
        }
        if start == MoveStart::Hop {
            new.facing = input;
        }

        (new, push, block_push, start)
    }

    // Where a push in dir moves this player, if it can: one tile on from where they are, or from where they're
    // hopping to once past halfway, if the map allows it and nobody's there. Both whether a push is possible
    // (StepContext::can_push) and the push itself (push) use this, so a push only goes where it was checked.
    pub fn push_destination(&self, dir : Input, ctx : &StepContext, map : &Map) -> Option<Pos> {
        let mut from = self.pos;
        if let MoveState::Moving(ms) = &self.move_state {
            if ms.past_halfway() {
                from = ms.target;
            }
        }

        let to = map.try_apply_input(ctx.frame_id, ctx.rules_state, &from, dir)?;
        if ctx.occupied(to, Some(self.id)) {
            return None;
        }
        Some(to)
    }

    pub fn push(&self, push : &Push, ctx : &StepContext, map : &Map) -> Self {
        if let Some(new_pos) = self.push_destination(push.dir, ctx, map) {
            let mut new = self.clone();
            let mut push_info = PushInfo::empty_at_frame(ctx.frame_id);
            push_info.pushed_by = Some(push.pushed_by);

            let mut moving_state = MovingState::with_push(new_pos, push_info);
            moving_state.remaining_ticks = PUSHED_MOVE_TICKS;

            new.move_state = MoveState::Moving(moving_state);
            new
        }
        else {
            self.clone()
        }
    }

    fn try_move(&self, input : Input, ctx : &StepContext, map : &Map) -> Option<(MovingState, Option<Push>, Option<BlockPush>)> {
        let mut push_info = PushInfo::empty_at_frame(ctx.frame_id);
        let mut push = None;
        let mut block_push = None;
        let new_pos = map.try_apply_input(ctx.frame_id, ctx.rules_state, &self.pos, input)?;

        // A block in the way: try to push it one tile in the hop direction. The block occupies the tile the player
        // is hopping into, so there's no player push on this move. A stationary player in the block's destination
        // is pushed on, killed in lava, or crushed if they have nowhere to go.
        if let Pos::Coord(coord) = new_pos {
            if let Some((block_id, block)) = ctx.blocks.block_at(coord) {
                let destination = block_push_destination(
                    block_id, block, input, ctx.frame_id, ctx.rules_state, ctx.blocks, map)?;
                let mut pushed_player = None;
                for (other_id, other) in ctx.player_states.iter() {
                    if other_id == self.id || other.play != PlayState::Playing {
                        continue;
                    }
                    let at_destination = other.pos == Pos::Coord(destination);
                    let moving_to_destination = match &other.move_state {
                        MoveState::Moving(moving) => moving.target == Pos::Coord(destination),
                        MoveState::Stationary => false,
                    };
                    if !at_destination && !moving_to_destination {
                        continue;
                    }
                    if !at_destination || other.move_state != MoveState::Stationary {
                        return None;
                    }
                    let def = map.block_region(block_id.round_id, block_id.region_index)?;
                    let outcome = pushed_player_outcome(
                        def, destination, input, ctx.frame_id, ctx.rules_state,
                        ctx.player_states, ctx.blocks, map)?;
                    pushed_player = Some(PushedPlayer { player : other_id, outcome });
                    break;
                }
                block_push = Some(BlockPush { id : block_id, by : self.id, destination, pushed_player });
                return Some((MovingState::with_push(new_pos, push_info), None, block_push));
            }
        }

        for (id, other_player) in ctx.player_states.iter() {
            // Skip over self and players not in the round.
            if id == self.id || other_player.play != PlayState::Playing {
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

        Some((MovingState::with_push(new_pos, push_info), push, block_push))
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
                if moving_state.past_halfway() {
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
        self.move_cooldown = MOVE_COOLDOWN_TICKS;
    }
}

impl PlayerState {
    // Where the simulation has this player on screen at frame, resolving a lillipad (log) to its precise x.
    pub fn realised_pos(&self, frame_id : u32, map : &Map, ruleset_fst : &CrossyRulesetFST) -> PreciseCoords {
        map.realise_pos(frame_id, &self.pos, ruleset_fst)
    }

    // Where a moving player is hopping to, in precise screen coordinates; None when standing.
    pub fn realised_target(&self, frame_id : u32, map : &Map, ruleset_fst : &CrossyRulesetFST) -> Option<PreciseCoords> {
        if let MoveState::Moving(ms) = &self.move_state {
            Some(map.realise_pos(frame_id, &ms.target, ruleset_fst))
        }
        else {
            None
        }
    }

    pub fn is_moving(&self) -> bool {
        matches!(self.move_state, MoveState::Moving(_))
    }
}

#[cfg(test)]
mod tests;
