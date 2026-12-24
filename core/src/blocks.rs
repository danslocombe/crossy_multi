use serde::{Deserialize, Serialize};

use crate::game::{CoordPos, Input, PlayerId, Pos};
use crate::map::{BlockRegionDef, Map, block_stage::BlockStageCell};
use crate::player::PlayState;
use crate::player_id_map::PlayerIdMap;
use crate::{crossy_ruleset::RulesState, player::PlayerState, events::Event};

// Pushable blocks (docs/pushable-blocks.md): fixed map regions, each with a fixed maximum of blocks that must stay
// inside the region. Only regions in the active band around the screen are in GameState; offscreen regions are
// dropped and start again from their map definition if they ever come back.
//
// Blocks are derived state: peers only send player inputs, and the deterministic simulation derives every push.
// Block state is in GameState, so it is checksummed, kept in rollback history, and sent to late joiners in Welcome.

pub const MAX_BLOCKS_PER_REGION : usize = 4;
pub const MAX_ACTIVE_BLOCK_REGIONS : usize = 4;

// How many ticks a pushed block takes to move one tile. Same feel as a pushed player.
pub const BLOCK_PUSH_TICKS : u32 = 5;

// How far above and below the screen a region stays active. Chosen so a region is active before a player can reach
// it (the map generates GENERATE_AHEAD_ROWS rows ahead) and stays active until nothing can still touch it.
pub const BLOCK_REGION_BAND_ABOVE : i32 = 24;
pub const BLOCK_REGION_BAND_BELOW : i32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockRegionBounds {
    pub x_min : i32,
    pub x_max_exclusive : i32,
    pub y_min : i32,
    pub y_max_exclusive : i32,
}

impl BlockRegionBounds {
    pub fn contains(&self, pos : CoordPos) -> bool {
        pos.x >= self.x_min && pos.x < self.x_max_exclusive
            && pos.y >= self.y_min && pos.y < self.y_max_exclusive
    }

    pub fn intersects_y(&self, y_min : i32, y_max_exclusive : i32) -> bool {
        self.y_min < y_max_exclusive && self.y_max_exclusive > y_min
    }
}

// A block's stable identity while its region is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockId {
    pub round_id : u8,
    pub region_index : u16,
    pub slot : u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlockMoveState {
    Stationary,
    Moving { remaining_ticks : u32, target : CoordPos },
    // A block consumed into lava: this slot is now a bridge at pos (safe walkable tile, no longer a block).
    Bridge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockSlot {
    pub pos : CoordPos,
    pub move_state : BlockMoveState,
}

impl BlockSlot {
    pub fn empty() -> Self {
        Self { pos : CoordPos::new(0, 0), move_state : BlockMoveState::Stationary }
    }

    pub fn occupies(&self, pos : CoordPos) -> bool {
        if matches!(self.move_state, BlockMoveState::Bridge) {
            return false;
        }
        if self.pos == pos {
            return true;
        }
        match self.move_state {
            BlockMoveState::Stationary | BlockMoveState::Bridge => false,
            BlockMoveState::Moving { target, .. } => target == pos,
        }
    }

    pub fn is_moving(&self) -> bool {
        matches!(self.move_state, BlockMoveState::Moving { .. })
    }

    pub fn is_bridge(&self) -> bool {
        matches!(self.move_state, BlockMoveState::Bridge)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveBlockRegion {
    pub round_id : u8,
    pub region_index : u16,
    pub block_count : u8,
    pub blocks : [BlockSlot; MAX_BLOCKS_PER_REGION],
}

impl ActiveBlockRegion {
    pub fn from_def(round_id : u8, def : &BlockRegionDef) -> Self {
        let mut blocks = [BlockSlot::empty(); MAX_BLOCKS_PER_REGION];
        for i in 0..(def.block_count as usize).min(MAX_BLOCKS_PER_REGION) {
            blocks[i] = BlockSlot { pos : def.initial_blocks[i], move_state : BlockMoveState::Stationary };
        }
        Self {
            round_id,
            region_index : def.index,
            block_count : def.block_count.min(MAX_BLOCKS_PER_REGION as u8),
            blocks,
        }
    }

    fn same_region(&self, round_id : u8, region_index : u16) -> bool {
        self.round_id == round_id && self.region_index == region_index
    }
}

// The active regions, in bounded fixed-size slots. Slot order is whatever keeps existing regions in place and fills
// free slots in map order: the same on every peer because it only depends on GameState and Map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveBlockRegions {
    pub regions : [Option<ActiveBlockRegion>; MAX_ACTIVE_BLOCK_REGIONS],
}

impl Default for ActiveBlockRegions {
    fn default() -> Self {
        Self::new()
    }
}

impl ActiveBlockRegions {
    pub fn new() -> Self {
        Self { regions : [None; MAX_ACTIVE_BLOCK_REGIONS] }
    }

    pub fn count(&self) -> usize {
        let mut count = 0;
        for region in self.regions.iter() {
            if region.is_some() {
                count += 1;
            }
        }
        count
    }

    // The region and block at a tile, if a block occupies it (standing there or moving to/from it).
    pub fn block_at(&self, pos : CoordPos) -> Option<(BlockId, BlockSlot)> {
        for region in self.regions.iter() {
            let Some(region) = region else {
                continue;
            };
            for slot in 0..region.block_count as usize {
                let block = region.blocks[slot];
                if block.occupies(pos) {
                    return Some((
                        BlockId {
                            round_id : region.round_id,
                            region_index : region.region_index,
                            slot : slot as u8,
                        },
                        block,
                    ));
                }
            }
        }
        None
    }

    pub fn block_id_at(&self, pos : CoordPos) -> Option<BlockId> {
        match self.block_at(pos) {
            Some((id, _)) => Some(id),
            None => None,
        }
    }

    pub fn block(&self, id : BlockId) -> Option<BlockSlot> {
        for region in self.regions.iter() {
            let Some(region) = region else {
                continue;
            };
            if !region.same_region(id.round_id, id.region_index) {
                continue;
            }
            if (id.slot as usize) >= region.block_count as usize {
                return None;
            }
            return Some(region.blocks[id.slot as usize]);
        }
        None
    }

    // Starts a push: the block starts moving to destination. Returns its old position (for the event).
    pub fn start_push(&mut self, id : BlockId, destination : CoordPos) -> Option<CoordPos> {
        for region in self.regions.iter_mut() {
            let Some(region) = region else {
                continue;
            };
            if !region.same_region(id.round_id, id.region_index) {
                continue;
            }
            if (id.slot as usize) >= region.block_count as usize {
                return None;
            }
            let block = &mut region.blocks[id.slot as usize];
            let from = block.pos;
            block.move_state = BlockMoveState::Moving {
                remaining_ticks : BLOCK_PUSH_TICKS,
                target : destination,
            };
            return Some(from);
        }
        None
    }

    pub fn has_bridge_at(&self, pos : CoordPos) -> bool {
        for region in self.regions.iter() {
            let Some(region) = region else {
                continue;
            };
            for slot in 0..region.block_count as usize {
                let block = region.blocks[slot];
                if block.is_bridge() && block.pos == pos {
                    return true;
                }
            }
        }
        false
    }

    // Advances blocks that are already moving. Does not decrement a block started this tick (called before players
    // move). A block landing on an unfilled Lava cell becomes a bridge there.
    pub fn tick_moving(&mut self, map : &Map, rules_state : &RulesState, events : &mut Vec<Event>) {
        let snapshot = *self;
        let round_id = rules_state.fst.get_round_id();
        for region in self.regions.iter_mut() {
            let Some(region) = region else {
                continue;
            };
            for slot in 0..region.block_count as usize {
                let block = &mut region.blocks[slot];
                let BlockMoveState::Moving { remaining_ticks, target } = block.move_state else {
                    continue;
                };
                match remaining_ticks.checked_sub(1) {
                    Some(remaining) => {
                        block.move_state = BlockMoveState::Moving { remaining_ticks : remaining, target };
                    }
                    None => {
                        block.pos = target;
                        let new_bridge = map.block_stage_cell(round_id, target) == Some(BlockStageCell::Lava)
                            && !snapshot.has_bridge_at(target);
                        if new_bridge {
                            block.move_state = BlockMoveState::Bridge;
                            events.push(Event::BlockBridged {
                                block : BlockId { round_id : region.round_id, region_index : region.region_index, slot : slot as u8 },
                                at : target,
                            });
                        }
                        else {
                            block.move_state = BlockMoveState::Stationary;
                        }
                    }
                }
            }
        }
    }

    // Keeps only regions in the active band for this rules state around y band, creating newly active ones from
    // their map definitions. Works from simulation state, never the client camera.
    pub fn sync_to_band(&mut self, map : &Map, rules_state : &RulesState) {
        let round_id = rules_state.fst.get_round_id();
        let screen_y = rules_state.fst.get_screen_y();
        let band_min = screen_y - BLOCK_REGION_BAND_ABOVE;
        let band_max = screen_y + crate::SCREEN_SIZE + BLOCK_REGION_BAND_BELOW;

        let defs = map.block_regions(round_id);

        // Drop regions that have left the band or belong to another round.
        for slot in self.regions.iter_mut() {
            let mut keep = false;
            if let Some(region) = region_ref(slot) {
                if region.round_id == round_id {
                    for def in defs.iter() {
                        if def.index == region.region_index && def.bounds.intersects_y(band_min, band_max) {
                            keep = true;
                            break;
                        }
                    }
                }
            }
            if !keep {
                *slot = None;
            }
        }

        // Add newly active regions, in map order, into the first free slots.
        for def in defs.iter() {
            if !def.bounds.intersects_y(band_min, band_max) {
                continue;
            }
            if self.contains_region(round_id, def.index) {
                continue;
            }
            let mut free = None;
            for i in 0..self.regions.len() {
                if self.regions[i].is_none() {
                    free = Some(i);
                    break;
                }
            }
            if let Some(i) = free {
                self.regions[i] = Some(ActiveBlockRegion::from_def(round_id, def));
            }
            else {
                debug_assert!(false, "more than {} active block regions", MAX_ACTIVE_BLOCK_REGIONS);
                break;
            }
        }
    }

    fn contains_region(&self, round_id : u8, region_index : u16) -> bool {
        for region in self.regions.iter() {
            if let Some(region) = region {
                if region.same_region(round_id, region_index) {
                    return true;
                }
            }
        }
        false
    }
}

fn region_ref(slot : &Option<ActiveBlockRegion>) -> Option<&ActiveBlockRegion> {
    match slot {
        Some(region) => Some(region),
        None => None,
    }
}

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy)]
pub enum PushedPlayerOutcome {
    // The victim is pushed to this tile (it may be Lava: they die on arrival unless it is bridged).
    Push(CoordPos),
    // The victim has nowhere to go: crushed by the block.
    Crush,
}

#[derive(Debug, Clone, Copy)]
pub struct PushedPlayer {
    pub player : PlayerId,
    pub outcome : PushedPlayerOutcome,
}

// What a player's hop starts: a block pushed, and a player the block pushes on, if any.
#[derive(Debug, Clone, Copy)]
pub struct BlockPush {
    pub id : BlockId,
    pub by : PlayerId,
    pub destination : CoordPos,
    pub pushed_player : Option<PushedPlayer>,
}

// Whether a block can be pushed in dir, returning its destination (ignoring players, which player.rs handles for
// the two-stage push). Stage cells restrict destinations: Floor/bridge/Lava allowed, Wall/NoBlock blocked.
pub fn block_push_destination(
    id : BlockId,
    block : BlockSlot,
    dir : Input,
    frame_id : u32,
    rules_state : &RulesState,
    blocks : &ActiveBlockRegions,
    map : &Map,
) -> Option<CoordPos> {
    if block.is_moving() || block.is_bridge() {
        return None;
    }

    let def = map.block_region(id.round_id, id.region_index)?;
    let destination = block.pos.apply_input(dir);
    if !def.bounds.contains(destination) {
        return None;
    }
    let round_id = rules_state.fst.get_round_id();
    if let Some(cell) = map.block_stage_cell(round_id, destination) {
        match cell {
            BlockStageCell::Wall | BlockStageCell::NoBlock => return None,
            BlockStageCell::Floor | BlockStageCell::Lava => {},
        }
    }
    else if map.block_solid(frame_id, rules_state, destination) {
        return None;
    }
    if blocks.block_id_at(destination).is_some() {
        return None;
    }
    Some(destination)
}

// What happens to a stationary Playing victim of a block being pushed in dir: pushed on, killed in lava (handled on
// landing), or crushed if there is nowhere valid to go. None means the block push itself is blocked.
pub fn pushed_player_outcome(
    def : &BlockRegionDef,
    victim_pos : CoordPos,
    dir : Input,
    frame_id : u32,
    rules_state : &RulesState,
    player_states : &PlayerIdMap<PlayerState>,
    blocks : &ActiveBlockRegions,
    map : &Map,
) -> Option<PushedPlayerOutcome> {
    let round_id = rules_state.fst.get_round_id();
    let target = victim_pos.apply_input(dir);
    let stage = map.block_stage_cell(round_id, victim_pos).is_some();

    // Another block or another Playing player in the way: this crushed the single victim (no further chain).
    if blocks.block_id_at(target).is_some() {
        return Some(PushedPlayerOutcome::Crush);
    }
    for (_, player) in player_states.iter() {
        if player.play != PlayState::Playing {
            continue;
        }
        if player.pos == Pos::Coord(target) {
            return Some(PushedPlayerOutcome::Crush);
        }
        if let crate::player::MoveState::Moving(moving) = &player.move_state {
            if moving.target == Pos::Coord(target) {
                return Some(PushedPlayerOutcome::Crush);
            }
        }
    }

    if stage {
        match map.block_stage_cell(round_id, target) {
            None | Some(BlockStageCell::Wall) => return Some(PushedPlayerOutcome::Crush),
            Some(BlockStageCell::Floor) | Some(BlockStageCell::NoBlock) | Some(BlockStageCell::Lava) => {
                return Some(PushedPlayerOutcome::Push(target));
            }
        }
    }

    if !def.bounds.contains(target) {
        return None;
    }
    if map.block_solid(frame_id, rules_state, target) {
        return Some(PushedPlayerOutcome::Crush);
    }
    Some(PushedPlayerOutcome::Push(target))
}
