use std::collections::{BTreeMap, BTreeSet, VecDeque};

use froggy_rand::FroggyRand;

use crate::bitmap::BitMap;
use crate::blocks::{BlockRegionBounds, MAX_BLOCKS_PER_REGION};
use crate::game::CoordPos;
use crate::{Input, ALL_INPUTS};

use super::{BlockRegionDef, PathDescr, Row, RowId, RowType};

// Block/lava stages (docs/pushable-blocks.md). A stage is generated as a whole and verified as a graph of
// (blocks, bridges, player component) states before its rows are added to the map.
//
// Local grid coordinates: y = 0 is the bottom row (entered from the row below), y = height - 1 is the top row
// (exiting upward). World y goes the other way, so local y = world_bottom_y - world_y.

pub const BLOCK_STAGE_WALL_WIDTH : i32 = 2;
const STAGE_WIDTH : i32 = 20;
const HEIGHTS : [i32; 4] = [5, 5, 6, 7];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockStageCell {
    Wall,
    Floor,
    NoBlock,
    Lava,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockStageCells {
    pub walls : BitMap,
    pub no_block : BitMap,
    pub lava : BitMap,
}

impl BlockStageCells {
    pub fn empty() -> Self {
        Self { walls : BitMap::default(), no_block : BitMap::default(), lava : BitMap::default() }
    }

    pub fn cell(&self, x : i32) -> BlockStageCell {
        if x < 0 || x >= STAGE_WIDTH {
            return BlockStageCell::Wall;
        }
        if self.walls.get(x) {
            BlockStageCell::Wall
        }
        else if self.no_block.get(x) {
            BlockStageCell::NoBlock
        }
        else if self.lava.get(x) {
            BlockStageCell::Lava
        }
        else {
            BlockStageCell::Floor
        }
    }

    fn set(&mut self, x : i32, cell : BlockStageCell) {
        self.walls.set(x, cell == BlockStageCell::Wall);
        self.no_block.set(x, cell == BlockStageCell::NoBlock);
        self.lava.set(x, cell == BlockStageCell::Lava);
    }
}

#[derive(Debug, Clone)]
pub struct BlockStageDescr {
    pub path_descr : PathDescr,
    pub seed : u32,
    pub y : i32,
    pub cells : BlockStageCells,
}

fn outside_walls(x : i32, wall_width : i32) -> bool {
    x <= wall_width || x >= (STAGE_WIDTH - 1 - wall_width)
}

#[derive(Debug, Clone)]
struct StageGrid {
    height : i32,
    // cells[y] indexed by x; local y=0 bottom, y=height-1 top.
    cells : Vec<Vec<BlockStageCell>>,
    // Local positions, sorted by tile id when states are made.
    blocks : Vec<CoordPos>,
}

impl StageGrid {
    fn cell(&self, x : i32, y : i32) -> BlockStageCell {
        if x < 0 || x >= STAGE_WIDTH || y < 0 || y >= self.height {
            return BlockStageCell::Wall;
        }
        self.cells[y as usize][x as usize]
    }

    fn set(&mut self, x : i32, y : i32, cell : BlockStageCell) {
        if x >= 0 && x < STAGE_WIDTH && y >= 0 && y < self.height {
            self.cells[y as usize][x as usize] = cell;
        }
    }

    fn cells_row(&self, y : i32) -> BlockStageCells {
        let mut cells = BlockStageCells::empty();
        for x in 0..STAGE_WIDTH {
            cells.set(x, self.cell(x, y));
        }
        cells
    }
}

fn generate_candidate(rand : FroggyRand, height : i32, entry_open : &[bool]) -> Option<StageGrid> {
    let mut cells = Vec::with_capacity(height as usize);
    for _ in 0..height {
        cells.push(vec![BlockStageCell::Floor; STAGE_WIDTH as usize]);
    }
    let mut grid = StageGrid { height, cells, blocks : Vec::new() };

    // Side walls, with a NoBlock strip next to them so blocks can't be pushed flush against the sides.
    for y in 0..height {
        for x in 0..STAGE_WIDTH {
            if outside_walls(x, BLOCK_STAGE_WALL_WIDTH) {
                grid.set(x, y, BlockStageCell::Wall);
            }
        }
    }

    let barrier_y = height - 2;
    let top_y = height - 1;

    // Barrier row across the interior: walls and at least one lava column (blocks bridge it).
    let mut barrier_lava = [false; STAGE_WIDTH as usize];
    let lava_count = (1 + (rand.gen_unit("barrier_lava_count") * 3.0) as i32).min(4);
    let mut chosen = 0;
    for _ in 0..32 {
        if chosen >= lava_count {
            break;
        }
        let x = 3 + (rand.gen_unit(("barrier_lava_x", chosen)) * 14.0) as i32;
        let x = x.min(16);
        if x >= 3 && x <= 16 && !barrier_lava[x as usize] {
            barrier_lava[x as usize] = true;
            chosen += 1;
        }
    }
    // Always one lava column if the random picks failed.
    if chosen == 0 {
        barrier_lava[9] = true;
    }

    for x in 0..STAGE_WIDTH {
        grid.set(x, top_y, BlockStageCell::Floor);
        grid.set(x, 0, BlockStageCell::Floor);
        if x >= 3 && x <= 16 {
            grid.set(x, barrier_y, if barrier_lava[x as usize] { BlockStageCell::Lava } else { BlockStageCell::Wall });
        }
        if x == 3 || x == 16 {
            grid.set(x, 0, BlockStageCell::NoBlock);
            grid.set(x, top_y, BlockStageCell::NoBlock);
        }
    }

    // The row under the barrier: Floor under lava columns (to push a block up into the lava), NoBlock under walls
    // (so blocks can't get wedged against a barrier wall), borders NoBlock.
    let funnel_y = barrier_y - 1;
    for x in 3..=16 {
        let cell = if x == 3 || x == 16 {
            BlockStageCell::NoBlock
        }
        else if barrier_lava[x as usize] {
            BlockStageCell::Floor
        }
        else {
            BlockStageCell::NoBlock
        };
        grid.set(x, funnel_y, cell);
    }

    // Lower area: side NoBlock borders, mostly Floor. Interior crush walls are kept to rows with Floor above and
    // below (so a block can be pushed back around them rather than wedged), with a few NoBlock patches.
    for y in 1..funnel_y {
        for x in 3..=16 {
            if x == 3 || x == 16 {
                grid.set(x, y, BlockStageCell::NoBlock);
                continue;
            }
            let roll = rand.gen_unit(("lower", x, y));
            if roll < 0.04 {
                grid.set(x, y, BlockStageCell::NoBlock);
            }
            else if roll < 0.07 && y >= 2 && y <= funnel_y - 1 {
                grid.set(x, y, BlockStageCell::Wall);
            }
        }
    }

    // Keep the bottom entry and top exit rows NoBlock: players walk them, blocks can't be pushed onto them (so a
    // block can never be stranded at the top/bottom edge).
    for x in 4..=15 {
        grid.set(x, 0, BlockStageCell::NoBlock);
        grid.set(x, top_y, BlockStageCell::NoBlock);
    }

    // At least one open entry column in the stage interior from the row below.
    let mut any_entry = false;
    for x in 4..=15 {
        if entry_open.get(x as usize).copied().unwrap_or(false) {
            any_entry = true;
        }
    }
    if !any_entry {
        return None;
    }

    // Place the blocks on Floor cells below the barrier (not the bottom row, not the funnel NoBlock cells).
    let block_count = 1 + rand.gen_usize_range("block_count_extra", 0, 1) as usize;
    let mut floors = Vec::new();
    for y in 1..funnel_y {
        for x in 4..=15 {
            if grid.cell(x, y) == BlockStageCell::Floor {
                floors.push(CoordPos::new(x, y));
            }
        }
    }
    for y in 0..height {
        for x in 4..=15 {
            if y == funnel_y && grid.cell(x, y) == BlockStageCell::Floor {
                floors.push(CoordPos::new(x, y));
            }
        }
    }
    if floors.len() < block_count {
        return None;
    }
    let mut used = Vec::new();
    for i in 0..block_count {
        let mut placed = false;
        for _ in 0..16 {
            let index = rand.gen_usize_range(("block_at", i), 0, floors.len() - 1);
            let pos = floors[index];
            if !used.contains(&pos) && grid.cell(pos.x, pos.y) == BlockStageCell::Floor {
                grid.blocks.push(pos);
                used.push(pos);
                placed = true;
                break;
            }
        }
        if !placed {
            return None;
        }
    }

    Some(grid)
}

pub fn try_gen_block_stage(
    rand : FroggyRand,
    row_id_0 : RowId,
    entry_open : &[bool],
    rows : &mut Vec<Row>,
    regions : &mut Vec<BlockRegionDef>,
) -> bool {
    let height = *rand.choose("block_stage_len", &HEIGHTS);

    'outer: for i in 0..64 {
        let rand = rand.subrand(i);
        let Some(mut grid) = generate_candidate(rand, height, entry_open) else {
            continue 'outer;
        };

        for j in 0..4 {
            match verify_stage_graph(&grid, entry_open) {
                StageVerifyResult::Success => {
                    let bottom_y = row_id_0.to_y();
                    for row in 0..height {
                        let rid = RowId(row_id_0.0 + row as u32);
                        let y = rid.to_y();
                        rows.push(Row {
                            row_id : rid,
                            row_type : RowType::BlockStage(BlockStageDescr {
                                path_descr : PathDescr { wall_width : BLOCK_STAGE_WALL_WIDTH as u32 },
                                seed : rand.gen(("stage_seed", row)) as u32,
                                y,
                                cells : grid.cells_row(row),
                            }),
                        });
                    }

                    let mut initial_blocks = [CoordPos::new(0, 0); MAX_BLOCKS_PER_REGION];
                    for (i, block) in grid.blocks.iter().enumerate() {
                        initial_blocks[i] = CoordPos::new(block.x, bottom_y - block.y);
                    }
                    regions.push(BlockRegionDef {
                        index : 0,
                        bounds : BlockRegionBounds {
                            x_min : 0,
                            x_max_exclusive : STAGE_WIDTH,
                            y_min : bottom_y - (height - 1),
                            y_max_exclusive : bottom_y + 1,
                        },
                        initial_blocks,
                        block_count : grid.blocks.len() as u8,
                    });
                    return true;
                }
                StageVerifyResult::Bad_DoesntReachEnd => {
                    // Open up the lower area and add another bridge column.
                    for y in 1..(height - 2) {
                        for x in 4..=15 {
                            if rand.gen_unit(("open", j, x, y)) < 0.15 {
                                grid.set(x, y, BlockStageCell::Floor);
                            }
                        }
                    }
                    let mut opened = false;
                    for x in 4..=15 {
                        if grid.cell(x, height - 2) == BlockStageCell::Wall && rand.gen_unit(("lava_more", j, x)) < 0.15 {
                            grid.set(x, height - 2, BlockStageCell::Lava);
                            opened = true;
                            break;
                        }
                    }
                    if !opened {
                        continue 'outer;
                    }
                }
                StageVerifyResult::Bad_Trivial => {
                    // Add an obstacle in the lower area.
                    for y in 1..(height - 2) {
                        for x in 4..=15 {
                            if grid.cell(x, y) == BlockStageCell::Floor && rand.gen_unit(("block_more", j, x, y)) < 0.15 {
                                grid.set(x, y, BlockStageCell::NoBlock);
                            }
                        }
                    }
                }
                StageVerifyResult::Bad_Zork => {
                    continue 'outer;
                }
            }
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageVerifyResult {
    Success,
    Bad_DoesntReachEnd,
    Bad_Zork,
    Bad_Trivial,
}

// A state is the set of movable blocks, the set of filled lava bridges and the player's walkable component (by its
// smallest tile id). Tile ids fit in u8: 20 columns by at most 9 rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct StageState {
    block_count : u8,
    blocks : [u8; MAX_BLOCKS_PER_REGION],
    bridge_count : u8,
    bridges : [u8; MAX_BLOCKS_PER_REGION],
    player_anchor : u8,
}

impl StageState {
    fn new() -> Self {
        Self {
            block_count : 0,
            blocks : [0; MAX_BLOCKS_PER_REGION],
            bridge_count : 0,
            bridges : [0; MAX_BLOCKS_PER_REGION],
            player_anchor : 0,
        }
    }

    fn has_block(&self, tile : u8) -> bool {
        for i in 0..self.block_count as usize {
            if self.blocks[i] == tile {
                return true;
            }
        }
        false
    }

    fn has_bridge(&self, tile : u8) -> bool {
        for i in 0..self.bridge_count as usize {
            if self.bridges[i] == tile {
                return true;
            }
        }
        false
    }
}

fn tile_id(x : i32, y : i32) -> u8 {
    (y * STAGE_WIDTH + x) as u8
}

fn tile_pos(id : u8) -> (i32, i32) {
    let id = id as i32;
    (id % STAGE_WIDTH, id / STAGE_WIDTH)
}

fn local_apply(pos : (i32, i32), dir : Input) -> (i32, i32) {
    match dir {
        Input::Up => (pos.0, pos.1 + 1),
        Input::Down => (pos.0, pos.1 - 1),
        Input::Left => (pos.0 - 1, pos.1),
        Input::Right => (pos.0 + 1, pos.1),
        Input::None => pos,
    }
}

fn tile_walkable(grid : &StageGrid, state : &StageState, x : i32, y : i32) -> bool {
    if x < 0 || x >= STAGE_WIDTH || y < 0 || y >= grid.height {
        return false;
    }
    let tile = tile_id(x, y);
    if state.has_block(tile) {
        return false;
    }
    match grid.cell(x, y) {
        BlockStageCell::Wall => false,
        BlockStageCell::Floor | BlockStageCell::NoBlock => true,
        BlockStageCell::Lava => state.has_bridge(tile),
    }
}

// Flood-fill the player's walkable component from `start`. Returns (anchor, visited, touches_top).
fn component_from(grid : &StageGrid, state : &StageState, start : (i32, i32)) -> (u8, [u64; 3], bool) {
    let mut visited = [0u64; 3];
    let mut anchor = 255u8;
    let mut touches_top = false;
    let mut queue = VecDeque::new();
    let start_id = tile_id(start.0, start.1);
    queue.push_back(start_id);
    visited[(start_id / 64) as usize] |= 1 << (start_id % 64);

    while let Some(id) = queue.pop_front() {
        if id < anchor {
            anchor = id;
        }
        let (x, y) = tile_pos(id);
        if y == grid.height - 1 {
            touches_top = true;
        }
        for dir in ALL_INPUTS {
            let next = local_apply((x, y), dir);
            if !tile_walkable(grid, state, next.0, next.1) {
                continue;
            }
            let next_id = tile_id(next.0, next.1);
            let mask = 1u64 << (next_id % 64);
            if visited[(next_id / 64) as usize] & mask != 0 {
                continue;
            }
            visited[(next_id / 64) as usize] |= mask;
            queue.push_back(next_id);
        }
    }

    (anchor, visited, touches_top)
}

fn is_visited(visited : &[u64; 3], id : u8) -> bool {
    visited[(id / 64) as usize] & (1u64 << (id % 64)) != 0
}

fn state_goal(grid : &StageGrid, state : &StageState) -> bool {
    let anchor_pos = tile_pos(state.player_anchor);
    if !tile_walkable(grid, state, anchor_pos.0, anchor_pos.1) {
        return false;
    }
    let (_, _, touches_top) = component_from(grid, state, anchor_pos);
    touches_top
}

fn state_player_visited(grid : &StageGrid, state : &StageState) -> [u64; 3] {
    let anchor_pos = tile_pos(state.player_anchor);
    let (_, visited, _) = component_from(grid, state, anchor_pos);
    visited
}

fn stage_transitions(grid : &StageGrid, state : &StageState) -> Vec<StageState> {
    let mut next_states = Vec::new();
    let visited = state_player_visited(grid, state);

    for bi in 0..state.block_count as usize {
        let block_tile = state.blocks[bi];
        let block_pos = tile_pos(block_tile);
        for dir in ALL_INPUTS {
            let behind = local_apply(block_pos, dir.invert());
            if behind.0 < 0 || behind.0 >= STAGE_WIDTH || behind.1 < 0 || behind.1 >= grid.height {
                continue;
            }
            let behind_id = tile_id(behind.0, behind.1);
            if !is_visited(&visited, behind_id) {
                continue;
            }
            let dest = local_apply(block_pos, dir);
            if dest.0 < 0 || dest.0 >= STAGE_WIDTH || dest.1 < 0 || dest.1 >= grid.height {
                continue;
            }
            let dest_tile = tile_id(dest.0, dest.1);
            if state.has_block(dest_tile) {
                continue;
            }
            let cell = grid.cell(dest.0, dest.1);
            let mut next = *state;
            match cell {
                BlockStageCell::Wall | BlockStageCell::NoBlock => {
                    continue;
                }
                BlockStageCell::Lava => {
                    if state.has_bridge(dest_tile) {
                        // Existing bridge: acts like floor; move the block there.
                        next.blocks[bi] = dest_tile;
                        sort_u8(&mut next.blocks[..next.block_count as usize]);
                    }
                    else {
                        // Consume the block into a bridge.
                        for k in bi..(next.block_count as usize - 1) {
                            next.blocks[k] = next.blocks[k + 1];
                        }
                        next.block_count -= 1;
                        if next.bridge_count as usize >= MAX_BLOCKS_PER_REGION {
                            continue;
                        }
                        next.bridges[next.bridge_count as usize] = dest_tile;
                        next.bridge_count += 1;
                        sort_u8(&mut next.bridges[..next.bridge_count as usize]);
                    }
                }
                BlockStageCell::Floor => {
                    next.blocks[bi] = dest_tile;
                    sort_u8(&mut next.blocks[..next.block_count as usize]);
                }
            }

            // The player ends on the block's old tile.
            if !tile_walkable(grid, &next, block_pos.0, block_pos.1) {
                continue;
            }
            let (anchor, _, _) = component_from(grid, &next, block_pos);
            next.player_anchor = anchor;
            next_states.push(next);
        }
    }
    next_states
}

fn sort_u8(values : &mut [u8]) {
    let mut i = 0;
    while i < values.len() {
        let mut j = i + 1;
        while j < values.len() {
            if values[j] < values[i] {
                let t = values[i];
                values[i] = values[j];
                values[j] = t;
            }
            j += 1;
        }
        i += 1;
    }
}

fn initial_states(grid : &StageGrid, entry_open : &[bool]) -> Vec<StageState> {
    let mut base = StageState::new();
    for block in grid.blocks.iter() {
        base.blocks[base.block_count as usize] = tile_id(block.x, block.y);
        base.block_count += 1;
    }
    sort_u8(&mut base.blocks[..base.block_count as usize]);

    let mut states = Vec::new();
    for x in 0..STAGE_WIDTH {
        if !entry_open.get(x as usize).copied().unwrap_or(false) {
            continue;
        }
        if !tile_walkable(grid, &base, x, 0) {
            continue;
        }
        let (anchor, _, _) = component_from(grid, &base, (x, 0));
        let mut state = base;
        state.player_anchor = anchor;
        if !states.contains(&state) {
            states.push(state);
        }
    }
    states
}

fn verify_stage_graph(grid : &StageGrid, entry_open : &[bool]) -> StageVerifyResult {
    let mut starts = initial_states(grid, entry_open);
    if starts.is_empty() {
        return StageVerifyResult::Bad_DoesntReachEnd;
    }

    let mut trivial = false;
    for state in starts.iter() {
        if state_goal(grid, state) {
            trivial = true;
        }
    }
    if trivial {
        return StageVerifyResult::Bad_Trivial;
    }

    let mut edges : BTreeMap<StageState, Vec<StageState>> = BTreeMap::new();
    let mut reachable : BTreeSet<StageState> = BTreeSet::new();
    let mut queue = VecDeque::new();
    for state in starts.iter() {
        if reachable.insert(*state) {
            queue.push_back(*state);
        }
    }
    let mut goals = Vec::new();

    while let Some(state) = queue.pop_front() {
        if state_goal(grid, &state) {
            goals.push(state);
        }
        let nexts = stage_transitions(grid, &state);
        for next in nexts.iter() {
            if reachable.insert(*next) {
                queue.push_back(*next);
            }
        }
        edges.insert(state, nexts);
    }

    if goals.is_empty() {
        return StageVerifyResult::Bad_DoesntReachEnd;
    }

    // Reverse reachability from all goal states, over the reachable graph.
    let mut reverse : BTreeMap<StageState, Vec<StageState>> = BTreeMap::new();
    for (from, tos) in edges.iter() {
        for to in tos.iter() {
            match reverse.get_mut(to) {
                Some(preds) => preds.push(*from),
                None => {
                    let mut preds = Vec::new();
                    preds.push(*from);
                    reverse.insert(*to, preds);
                }
            }
        }
    }
    let mut can_reach_goal : BTreeSet<StageState> = BTreeSet::new();
    let mut rqueue = VecDeque::new();
    for goal in goals.iter() {
        if can_reach_goal.insert(*goal) {
            rqueue.push_back(*goal);
        }
    }
    while let Some(state) = rqueue.pop_front() {
        if let Some(preds) = reverse.get(&state) {
            for pred in preds.iter() {
                if can_reach_goal.insert(*pred) {
                    rqueue.push_back(*pred);
                }
            }
        }
    }
    for state in reachable.iter() {
        if !can_reach_goal.contains(state) {
            return StageVerifyResult::Bad_Zork;
        }
    }

    let _ = &mut starts;
    StageVerifyResult::Success
}

#[cfg(test)]
mod tests;
