use std::hash::Hash;

use icy::IcyDescr;
use block_stage::BlockStageCell;
use froggy_rand::FroggyRand;

pub mod road;
pub mod river;
pub mod obstacle_row;
pub mod bushes;
pub mod icy;
pub mod block_stage;
pub mod arena;

#[cfg(test)]
mod tests;

use road::Road;
use river::{River};
use obstacle_row::{ObstaclePlacement, ObstacleRowDescr};
use bushes::BushDescr;

use crate::crossy_ruleset::{CrossyRulesetFST, RulesState};
use crate::game::CoordPos;
use crate::blocks::{BlockRegionBounds, MAX_BLOCKS_PER_REGION};
use crate::SCREEN_SIZE;
use crate::{Pos, PreciseCoords, Input};

#[derive(Debug, Clone, Copy, Hash)]
pub struct RowId(u32);

#[derive(Debug, Clone)]
pub struct Row {
   pub row_id : RowId,

    pub row_type : RowType,
}

#[derive(Debug, Clone)]
pub struct RowWithY {
    pub y : i32,

    pub row : Row,
}

#[derive(Debug, Clone)]
pub enum RowType {
  River(ObstacleRowDescr),
  Road(ObstacleRowDescr),
  Path{ wall_width: u32, },
  Bushes(BushDescr),
  StartingBarrier,
  Stands,
  Lobby,
  LobbyRiver,
  LobbyStands,
  LobbyMain,
  LobbyRiverBankLower,
  IcyRow(IcyDescr),
  // A pushable block / lava / wall stage (block_stage.rs).
  BlockStage(block_stage::BlockStageDescr),
  // The flies minigame's arena (flies.rs): grass, with blocks where `blocks` has a bit set (bit x for column x).
  Arena { blocks : u32 },
}

impl RowType {
    pub fn is_dangerous(&self) -> bool {
        match self {
            RowType::River(_) => true,
            RowType::Road(_) => true,
            _ => false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RiverDescr {
    seed : u32,
}

#[derive(Debug, Clone)]
pub struct PathDescr {
    pub wall_width : u32,
}

// How far above the top of the screen (the rules' screen_y) the map is generated, in rows.
// The client reads about 13 rows above its camera (cars and logs near the screen, up a road or river's rows), and
// its camera pans down from up to 44 rows above the start before a round (CAMERA_MAX_ROWS_ABOVE_SCREEN).
pub const GENERATE_AHEAD_ROWS : i32 = 64;

// The flies minigame's arena (flies.rs) is a round of the map of its own, under this id (no race gets this far).
pub const ARENA_ROUND_ID : u8 = 255;

// The bottom of the level: rows below it are never generated (and asking for them is a bug).
pub const LEVEL_BOTTOM_Y : i32 = SCREEN_SIZE;

// What a read past what's generated gets in release builds, after logging once. (Debug builds assert.)
static FALLBACK_ROW : Row = Row {
    row_id : RowId(0),
    row_type : RowType::Path { wall_width : 0 },
};

static mut G_REPORTED_MISSING_ROW : bool = false;

// What moves along a row: a road's cars or a river's logs.
#[derive(Debug, Clone)]
enum RowObstacles {
    None,
    Road(Road),
    River(River),
}

#[derive(Debug, Clone)]
struct MapRow {
    row : Row,
    obstacles : RowObstacles,
}

// A static block region in a round's map (blocks.rs): where its blocks may move, and where they start. A region is
// its own thing, not a RowType: it spans rows and can overlay lobby rows, path rows, or a biome section.
#[derive(Debug, Clone, Copy)]
pub struct BlockRegionDef {
    pub index : u16,
    pub bounds : BlockRegionBounds,
    pub initial_blocks : [CoordPos; MAX_BLOCKS_PER_REGION],
    pub block_count : u8,
}

#[derive(Debug, Clone)]
struct MapRound {
    seed : u32,
    round_id : u8,
    gen_state_wall_width : i32,
    // Indexed by row id: rows[0] is the bottom of the level (y = 20), each next one a row further up.
    rows : Vec<MapRow>,
    // Static regions for pushable blocks, in the order generators registered them.
    block_regions : Vec<BlockRegionDef>,
}

#[derive(Clone, Debug)]
pub struct Map {
    seed : u32,
    // Indexed by round id. Round 0 is the lobby, always generated with seed 0.
    rounds : Vec<MapRound>,
    // ARENA_ROUND_ID's, once asked for.
    arena : Option<MapRound>,
    // What the arena is (arena.rs): ARENA_LAYOUT's, unless set_arena_layout says otherwise.
    arena_layout : arena::ArenaLayout,
}

impl Map {
    pub fn new<T : Hash>(seed_key : T) -> Self {
        let seed = FroggyRand::new(0).gen(seed_key) as u32;
        Self::exact_seed(seed)
    }

    pub fn exact_seed(seed : u32) -> Self {
        let mut rounds = Vec::with_capacity(8);

        // Always set first map seed to zero
        rounds.push(MapRound::new(0, 0));

        Self {
            seed,
            rounds,
            arena : None,
            arena_layout : arena::arena_layout().clone(),
        }
    }

    // The flies arena's layout: its rows, room, starts and prize.
    pub fn arena_layout(&self) -> &arena::ArenaLayout {
        &self.arena_layout
    }

    // Plays another arena (made afresh the next time it's asked for).
    pub fn set_arena_layout(&mut self, layout : arena::ArenaLayout) {
        self.arena_layout = layout;
        self.arena = None;
    }

    // A round's rows, if it's been generated: rounds by id, and the arena.
    fn round(&self, round_id : u8) -> Option<&MapRound> {
        if round_id == ARENA_ROUND_ID {
            return self.arena.as_ref();
        }
        self.rounds.get(round_id as usize)
    }

    pub fn get_seed(&self) -> u32 {
        self.seed
    }

    // The static block regions of a round, or an empty slice if the round hasn't been generated (or has none).
    pub fn block_regions(&self, round_id : u8) -> &[BlockRegionDef] {
        match self.round(round_id) {
            Some(map_round) => &map_round.block_regions,
            None => &[],
        }
    }

    pub fn block_region(&self, round_id : u8, index : u16) -> Option<&BlockRegionDef> {
        for def in self.block_regions(round_id).iter() {
            if def.index == index {
                return Some(def);
            }
        }
        None
    }

    // The static cell of a block stage at pos, or None if that row isn't a block stage row (or isn't generated).
    pub fn block_stage_cell(&self, round_id : u8, pos : CoordPos) -> Option<BlockStageCell> {
        if pos.x < 0 || pos.x >= SCREEN_SIZE {
            return Some(BlockStageCell::Wall);
        }
        let map_row = self.try_map_row(round_id, pos.y)?;
        match &map_row.row.row_type {
            RowType::BlockStage(descr) => Some(descr.cells.cell(pos.x)),
            _ => None,
        }
    }

    // Whether a tile is solid for a block push: the map's rows, without Map::solid's dev invincible bypass.
    pub fn block_solid(&self, frame_id : u32, rule_state : &RulesState, pos : CoordPos) -> bool {
        if pos.x < 0 || pos.x >= SCREEN_SIZE {
            return true;
        }
        if pos.y >= SCREEN_SIZE {
            return true;
        }

        let round_id = rule_state.fst.get_round_id();
        if let Some(map_round) = self.round(round_id) {
            if map_round.seed == 0 && pos.y < 0 {
                return true;
            }
        }

        match self.map_row(round_id, pos.y) {
            Some(map_row) => map_row.row.solid(frame_id, rule_state, pos),
            None => true,
        }
    }

    // Generates round_id (and any rounds before it) up to GENERATE_AHEAD_ROWS above screen_y. Rows only depend on
    // the seed, the round and the rows below them, so when this runs doesn't change what's generated.
    pub fn generate_ahead(&mut self, round_id : u8, screen_y : i32) {
        self.generate_ahead_with_stages(round_id, screen_y, false);
    }

    // As generate_ahead, with the prototype block/lava stage generator on or off.
    pub fn generate_ahead_with_stages(&mut self, round_id : u8, screen_y : i32, block_stages : bool) {
        if round_id == ARENA_ROUND_ID {
            if self.arena.is_none() {
                self.arena = Some(MapRound::new_arena(self.seed, &self.arena_layout));
            }
            if let Some(arena) = self.arena.as_mut() {
                arena.generate_to_y(RowId::from_y(screen_y - GENERATE_AHEAD_ROWS), block_stages);
            }
            return;
        }

        while self.rounds.len() <= round_id as usize {
            let rid = self.rounds.len() as u8;
            self.rounds.push(MapRound::new(self.seed, rid));
        }

        self.rounds[round_id as usize].generate_to_y(RowId::from_y(screen_y - GENERATE_AHEAD_ROWS), block_stages);
    }

    // The row at y, or None if it isn't generated (or is below the bottom of the level).
    fn try_map_row(&self, round_id : u8, y : i32) -> Option<&MapRow> {
        if y > LEVEL_BOTTOM_Y {
            return None;
        }

        let round = self.round(round_id)?;
        round.rows.get((LEVEL_BOTTOM_Y - y) as usize)
    }

    fn map_row(&self, round_id : u8, y : i32) -> Option<&MapRow> {
        let row = self.try_map_row(round_id, y);
        if row.is_none() {
            self.report_missing_row(round_id, y);
        }
        row
    }

    fn report_missing_row(&self, round_id : u8, y : i32) {
        let generated_to = match self.round(round_id) {
            Some(round) => LEVEL_BOTTOM_Y + 1 - round.rows.len() as i32,
            None => LEVEL_BOTTOM_Y + 1,
        };

        debug_assert!(false,
            "Read map row y={} of round {} which isn't generated (generated up to y={}, bottom y={}); reads must stay within GENERATE_AHEAD_ROWS of the screen",
            y, round_id, generated_to, LEVEL_BOTTOM_Y);

        unsafe {
            if !G_REPORTED_MISSING_ROW {
                G_REPORTED_MISSING_ROW = true;
                crate::debug_logline(&format!("Error: read map row y={} of round {} which isn't generated (generated up to y={})", y, round_id, generated_to));
            }
        }
    }

    // Whether a tile of the flies arena is a wall or block (or outside it).
    pub fn arena_blocked(&self, pos : CoordPos) -> bool {
        if pos.x < 0 || pos.x >= SCREEN_SIZE {
            return true;
        }
        match self.try_map_row(ARENA_ROUND_ID, pos.y) {
            Some(map_row) => match map_row.row.row_type {
                RowType::Arena { blocks } => blocks & (1 << pos.x) != 0,
                _ => true,
            },
            None => true,
        }
    }

    pub fn get_row(&self, round : u8, y : i32) -> &Row {
        match self.map_row(round, y) {
            Some(map_row) => &map_row.row,
            None => &FALLBACK_ROW,
        }
    }

    // Every car on every road generated so far this round. (Grows as the round goes on: prefer get_cars_in_rows.)
    pub fn get_cars(&self, round : u8, frame_id : u32) -> Vec<ObstaclePlacement> {
        let mut cars = Vec::with_capacity(8);
        if let Some(map_round) = self.round(round) {
            for map_row in &map_round.rows {
                if let RowObstacles::Road(road) = &map_row.obstacles {
                    cars.extend(road.get_car_placements(frame_id));
                }
            }
        }
        cars
    }

    // Every log on every river generated so far this round. (Grows as the round goes on: prefer
    // get_lillipads_in_rows.)
    pub fn get_lillipads(&self, round : u8, frame_id : u32) -> Vec<ObstaclePlacement> {
        let mut lillipads = Vec::with_capacity(32);
        if let Some(map_round) = self.round(round) {
            for map_row in &map_round.rows {
                if let RowObstacles::River(river) = &map_row.obstacles {
                    lillipads.extend(river.get_lillipad_placements(frame_id));
                }
            }
        }
        lillipads
    }

    // The cars on roads in rows y_min to y_max (inclusive, clamped to the bottom of the level), bottom row first.
    pub fn get_cars_in_rows(&self, round : u8, frame_id : u32, y_min : i32, y_max : i32) -> Vec<ObstaclePlacement> {
        let mut cars = Vec::with_capacity(8);
        let mut y = y_max.min(LEVEL_BOTTOM_Y);
        while y >= y_min {
            if let Some(map_row) = self.map_row(round, y) {
                if let RowObstacles::Road(road) = &map_row.obstacles {
                    cars.extend(road.get_car_placements(frame_id));
                }
            }
            y -= 1;
        }
        cars
    }

    // The logs on rivers in rows y_min to y_max (inclusive, clamped to the bottom of the level), bottom row first.
    pub fn get_lillipads_in_rows(&self, round : u8, frame_id : u32, y_min : i32, y_max : i32) -> Vec<ObstaclePlacement> {
        let mut lillipads = Vec::with_capacity(32);
        let mut y = y_max.min(LEVEL_BOTTOM_Y);
        while y >= y_min {
            if let Some(map_row) = self.map_row(round, y) {
                if let RowObstacles::River(river) = &map_row.obstacles {
                    lillipads.extend(river.get_lillipad_placements(frame_id));
                }
            }
            y -= 1;
        }
        lillipads
    }

    pub fn collides_car(&self, frame_id : u32, round : u8, pos : CoordPos) -> bool {
        if let Some(map_row) = self.map_row(round, pos.y) {
            if let RowObstacles::Road(road) = &map_row.obstacles {
                return road.collides_car(frame_id, pos);
            }
        }

        false
    }

    // How far pos is from the nearest car on its row (centre to centre, in tiles), None if its row isn't a road.
    pub fn nearest_car_distance(&self, frame_id : u32, round : u8, pos : CoordPos) -> Option<f64> {
        if let Some(map_row) = self.map_row(round, pos.y) {
            if let RowObstacles::Road(road) = &map_row.obstacles {
                return road.nearest_car_distance(frame_id, pos);
            }
        }

        None
    }

    pub fn solid(&self, frame_id : u32, rule_state : &RulesState, pos : CoordPos) -> bool {
        if pos.x < 0 || pos.x >= SCREEN_SIZE {
            return true;
        }

        // Dev only: with invincible on, nothing blocks either (but the screen's edges), so a scripted run can't get
        // stuck behind trees or in an ice puzzle.
        if rule_state.config.invincible {
            return false;
        }

        if pos.y >= SCREEN_SIZE {
            return true;
        }

        let round_id = rule_state.fst.get_round_id();
        if let Some(map_round) = self.round(round_id) {
            if (map_round.seed == 0 && pos.y < 0) {
                return true;
            }
        }

        match self.map_row(round_id, pos.y) {
            Some(map_row) => map_row.row.solid(frame_id, rule_state, pos),
            None => true,
        }
    }

    pub fn lillipad_at_pos(&self, round_id : u8, frame_id : u32, pos : PreciseCoords, rule_state : &RulesState) -> Option<crate::LillipadId> {
        let map_row = self.map_row(round_id, pos.y)?;

        if let RowObstacles::River(river) = &map_row.obstacles {
            if let Some(lid) = river.lillipad_at_pos(round_id, frame_id, pos) {
                return Some(lid);
            }
        }

        if let RowType::LobbyRiver = &map_row.row.row_type {
            return river::lobby_raft_at_pos(round_id, pos, &rule_state.fst);
        }

        None
    }

    pub fn get_lillipad_screen_x(&self, frame_id : u32, lillipad : &crate::LillipadId, ruleset_fst : &CrossyRulesetFST) -> f64 {
        if let Some(map_row) = self.map_row(lillipad.round_id, lillipad.y) {
            if let RowType::LobbyRiver = &map_row.row.row_type {
                return river::lobby_raft_x(ruleset_fst) + lillipad.id as f64;
            }

            if let RowObstacles::River(river) = &map_row.obstacles {
                return river.get_lillipad_screen_x(frame_id, lillipad);
            }
        }

        panic!("Error, could not find a lillipad from lillipad_id {:?}", lillipad);
    }

    pub fn realise_pos(&self, frame_id : u32, pos : &crate::Pos, ruleset_fst : &CrossyRulesetFST) -> PreciseCoords {
        match pos {
            crate::Pos::Coord(coord) => {
                coord.to_precise()
            },
            crate::Pos::Lillipad(lilli_id) => {
                let x = self.get_lillipad_screen_x(frame_id, lilli_id, ruleset_fst);
                PreciseCoords{x, y: lilli_id.y}
            },
            _ => {
                unreachable!()
            }
        }
    }

    pub fn try_apply_input(&self, frame_id : u32, rule_state : &crate::crossy_ruleset::RulesState, pos : &crate::Pos, input : Input) -> Option<Pos> {
        let round_id = rule_state.fst.get_round_id();
        let pos = self.realise_pos(frame_id, pos, &rule_state.fst);
        let precise = pos.apply_input(input);

        if let Some(lillipad_id) = self.lillipad_at_pos(round_id, frame_id, precise, rule_state) {
            Some(Pos::Lillipad(lillipad_id))
        }
        else {
            let coord_pos = precise.to_coords();
            if (self.solid(frame_id, &rule_state, coord_pos)) {
                return None;
            }
            else {
                Some(Pos::Coord(coord_pos))
            }
        }
    }

    pub fn get_row_view(&self, round_id : u8, screen_y : i32) -> Vec<RowWithY>
    {
        let mut vec = Vec::with_capacity(32);

        // Starts at zero and goes negative as we progress up the level
        let range_y_min = screen_y;
        // Min with known bottom of level to avoid going out of bounds
        let range_y_max = (screen_y + (2 * 160)/8 + 6).min(160/8);
        for y in range_y_min..range_y_max {
            vec.push(RowWithY{
                y: y as i32,
                row: self.get_row(round_id, y).clone(),
            });
        }
        vec
    }
}

impl MapRound {
    fn new(seed : u32, round_id : u8) -> Self {
        let mut round = Self {
            seed,
            round_id,
            gen_state_wall_width : 0,
            rows : Vec::with_capacity(256),
            block_regions : Vec::new(),
        };

        if (round_id == 0) {
            round.generate_lobby();
        }
        else {
            round.initial_generate();
        }

        round
    }

    // The flies arena, from its layout.
    fn new_arena(seed : u32, layout : &arena::ArenaLayout) -> Self {
        let mut round = Self {
            seed,
            round_id : ARENA_ROUND_ID,
            gen_state_wall_width : 0,
            rows : Vec::with_capacity(64),
            block_regions : Vec::new(),
        };
        round.generate_arena(layout);
        round
    }

    // The id the next row pushed gets.
    fn next_row_id(&self) -> RowId {
        RowId(self.rows.len() as u32)
    }

    fn push_row(&mut self, row_type : RowType, obstacles : RowObstacles) {
        let row_id = self.next_row_id();
        self.rows.push(MapRow {
            row : Row {
                row_id,
                row_type,
            },
            obstacles,
        });
    }

    fn initial_generate(&mut self) {
        const STANDS_HEIGHT : u32 = 8;
        for _ in 0..STANDS_HEIGHT {
            self.push_row(RowType::Stands, RowObstacles::None);
        }

        self.push_row(RowType::StartingBarrier, RowObstacles::None);
    }

    fn generate_lobby(&mut self) {
        // One extra in lobby as we dont have the starting barrier
        for _ in 0..3 {
            self.push_row(RowType::LobbyRiverBankLower, RowObstacles::None);
        }

        for _ in 0..4 {
            self.push_row(RowType::LobbyRiver, RowObstacles::None);
        }

        for _ in 0..10 {
            self.push_row(RowType::LobbyMain, RowObstacles::None);
        }

        self.push_row(RowType::Lobby, RowObstacles::None);
        self.push_row(RowType::Lobby, RowObstacles::None);
        self.push_row(RowType::LobbyRiverBankLower, RowObstacles::None);

        // The prototype's lobby block pen: lower-left corner of LobbyMain, open ground away from the join spawn
        // square, outfit switchers and the lobby line (y 11, x 6 to 13 for a full game).
        let mut initial_blocks = [CoordPos::new(0, 0); MAX_BLOCKS_PER_REGION];
        initial_blocks[0] = CoordPos::new(4, 11);
        initial_blocks[1] = CoordPos::new(5, 12);
        let index = self.block_regions.len() as u16;
        self.block_regions.push(BlockRegionDef {
            index,
            bounds : BlockRegionBounds { x_min : 2, x_max_exclusive : 6, y_min : 10, y_max_exclusive : 14 },
            initial_blocks,
            block_count : 2,
        });
    }

    // The flies arena: its layout (arena.rs), a row of the map for each of its rows: walls and floor, or river.
    // Everything above it is wall too (generate_to_y).
    fn generate_arena(&mut self, layout : &arena::ArenaLayout) {
        // From the bottom of the level (y 20) up to the top of the screen (y 0).
        for y in (0..=LEVEL_BOTTOM_Y).rev() {
            if layout.river[y as usize] {
                self.push_row(RowType::LobbyRiver, RowObstacles::None);
            }
            else {
                self.push_row(RowType::Arena { blocks : layout.blocks[y as usize] }, RowObstacles::None);
            }
        }
    }

    fn generate_to_y(&mut self, row_id_target : RowId, block_stages : bool) {
        if self.round_id == ARENA_ROUND_ID {
            while self.next_row_id().0 <= row_id_target.0 {
                self.push_row(RowType::Arena { blocks : ARENA_ALL_BLOCKS }, RowObstacles::None);
            }
            return;
        }

        while self.next_row_id().0 <= row_id_target.0 {
            let row_id = self.next_row_id();
            let rng = FroggyRand::from_hash((self.seed, self.round_id, row_id));

            verbose_log!("Generating at {:?}, y={} | {:?}", row_id, row_id.to_y(), &rng);

            // Lobby
            if (self.seed == 0) {
                self.push_row(RowType::Lobby, RowObstacles::None);
                continue;
            }

            // Seed 0 is reserved for lobbies
            // We shouldnt generate any roads / rivers
            if (self.seed != 0 && rng.gen_unit("gen_feature") < 0.25) {
                verbose_log!("Generating obtacle row at y={}", row_id.to_y());

                // No ice straight after a river or more ice: a section's puzzle is checked stopping on a row below and
                // above it, and you'd slide from one section straight into the next.
                let prev_was_icy = match self.rows.last() {
                    Some(map_row) => matches!(map_row.row.row_type, RowType::River(_) | RowType::IcyRow(_) | RowType::BlockStage(_)),
                    None => false,
                };
                let mut entry_open = [true; SCREEN_SIZE as usize];
                if let Some(below) = self.rows.last() {
                    entry_open = open_columns(&below.row);
                }
                if !prev_was_icy && rng.gen_unit("feature_type") < 0.15
                {
                    // The puzzle has to be solvable entering from the open columns of the row below.
                    let mut icy_rows = Vec::new();
                    if icy::try_gen_icy_section(rng, row_id, &entry_open, &mut icy_rows)
                    {
                        // Success!
                        for row in icy_rows {
                            debug_assert!(row.row_id.0 == self.next_row_id().0);
                            self.push_row(row.row_type, RowObstacles::None);
                        }

                        // And leaving it upwards anywhere: the walls of the path above are no wider than the ice's
                        // (the next path row's walls are this, plus or minus one).
                        self.gen_state_wall_width = self.gen_state_wall_width.min(icy::ICE_WALL_WIDTH - 1);
                        continue;
                    }
                    else {
                        self.push_row(RowType::Path {
                            wall_width : self.gen_state_wall_width as u32,
                        }, RowObstacles::None);
                        continue;
                    }
                }
                else if block_stages && !prev_was_icy && rng.gen_unit("feature_type_stage") < 0.15
                {
                    let mut stage_rows = Vec::new();
                    let mut stage_regions = Vec::new();
                    if block_stage::try_gen_block_stage(rng, row_id, &entry_open, &mut stage_rows, &mut stage_regions)
                    {
                        for row in stage_rows {
                            debug_assert!(row.row_id.0 == self.next_row_id().0);
                            self.push_row(row.row_type, RowObstacles::None);
                        }
                        for mut def in stage_regions {
                            def.index = self.block_regions.len() as u16;
                            self.block_regions.push(def);
                        }
                        self.gen_state_wall_width = self.gen_state_wall_width.min(block_stage::BLOCK_STAGE_WALL_WIDTH - 1);
                        continue;
                    }
                    else {
                        self.push_row(RowType::Path {
                            wall_width : self.gen_state_wall_width as u32,
                        }, RowObstacles::None);
                        continue;
                    }
                }
                else if (rng.gen_unit("rouda") < 0.5) {
                    verbose_log!("Generating road");

                    let lanes = *rng.choose("road_lanes", &[1, 2, 3, 4, 5]);
                    let initial_direction = *rng.choose("road_initial_direction", &[true, false]);

                    verbose_log!("lanes {}, initial_direction {}", lanes, initial_direction);

                    for i in 0..(2 * lanes) {
                        let inverted = if i < lanes { initial_direction } else { !initial_direction };
                        let y = self.next_row_id().to_y();
                        verbose_log!("Adding road at {}", y);
                        let road = Road::new(self.seed, self.round_id, y, inverted);
                        self.push_row(RowType::Road(ObstacleRowDescr {
                            seed: self.seed,
                            inverted,
                        }), RowObstacles::Road(road));
                    }
                }
                else {
                    verbose_log!("Generating river");

                    let lanes = *rng.choose("river_lanes", &[2, 2, 3, 4]);
                    let river_direction = *rng.choose("river_direction", &[true, false]);

                    verbose_log!("lanes {}, river_direction {}", lanes, river_direction);

                    for _ in 0..lanes {
                        let y = self.next_row_id().to_y();
                        verbose_log!("Adding river at {}", y);
                        let river = River::new(self.seed, self.round_id, y, river_direction);
                        self.push_row(RowType::River(ObstacleRowDescr {
                            seed: self.seed,
                            inverted: river_direction,
                        }), RowObstacles::River(river));
                    }
                }
            }
            else {
                const WALL_WIDTH_MAX : i32 = 6;
                const WALL_WIDTH_MIN : i32 = 1;
                let new_wall_width = self.gen_state_wall_width + rng.choose("wall_width", &[-1, -1, 0, 0, 0, 0, 1, 1, 1]);
                self.gen_state_wall_width = new_wall_width.min(WALL_WIDTH_MAX).max(WALL_WIDTH_MIN);

                let path_descr = PathDescr {
                    wall_width : self.gen_state_wall_width as u32,
                };

                if (self.seed != 0 && rng.gen_unit("gen_bushes") < 0.25)
                {
                    let seed = rng.gen("bush_seed") as u32;
                    self.push_row(RowType::Bushes(BushDescr {
                        path_descr,
                        seed,
                        y : row_id.to_y(),
                    }), RowObstacles::None);
                }
                else
                {
                    self.push_row(RowType::Path {
                        wall_width : self.gen_state_wall_width as u32,
                    }, RowObstacles::None);
                }
            }
        }
    }
}

impl RowId {
    // Hackkyyyyy because we hardcode screen size.
    pub fn from_y(y : i32) -> Self {
        Self((SCREEN_SIZE - y) as u32)
    }

    pub fn to_y(self) -> i32 {
        (SCREEN_SIZE - self.0 as i32)
    }
}

// A row of the flies arena that's wall all the way across (above its picture).
const ARENA_ALL_BLOCKS : u32 = (1 << SCREEN_SIZE) - 1;

// Which columns of a row a player can stand on (in a round, with the starting barrier down), for checking an ice
// section above it can be entered.
fn open_columns(row : &Row) -> [bool; SCREEN_SIZE as usize] {
    const STANDS_WIDTH : i32 = 6;
    let mut open = [true; SCREEN_SIZE as usize];
    for x in 0..SCREEN_SIZE {
        open[x as usize] = match &row.row_type {
            RowType::Path { wall_width } => !outside_walls(x, *wall_width as i32),
            RowType::Bushes(descr) => !outside_walls(x, descr.path_descr.wall_width as i32),
            RowType::IcyRow(descr) => !(outside_walls(x, descr.path_descr.wall_width as i32) || descr.blocks.get(x)),
            RowType::BlockStage(descr) => matches!(descr.cells.cell(x), BlockStageCell::Floor | BlockStageCell::NoBlock),
            RowType::StartingBarrier | RowType::Stands => !outside_walls(x, STANDS_WIDTH),
            _ => true,
        };
    }
    open
}

fn outside_walls(x : i32, wall_width : i32) -> bool {
    x <= wall_width as i32 || x >= (SCREEN_SIZE - 1 - wall_width as i32)
}

impl Row {
    pub fn solid(&self, _frame_id : u32, rule_state : &RulesState, pos : CoordPos) -> bool {
        //debug_log!("Checking {:?} solid, assert value self.row_id.to_y() = {}", pos, self.row_id.to_y());
        assert!(self.row_id.to_y() == pos.y);
        let x = pos.x;

        const STANDS_WIDTH : i32 = 6;
        match &self.row_type {
            RowType::Path{wall_width} => {
                outside_walls(x, *wall_width as i32)
            },
            RowType::Arena { blocks } => {
                x < 0 || x >= SCREEN_SIZE || blocks & (1 << x) != 0
            },
            RowType::IcyRow(descr) => {
                // @Perf
                //let hydrated = descr.hydrate();
                outside_walls(x, descr.path_descr.wall_width as i32) || descr.blocks.get(x)
            }
            RowType::BlockStage(descr) => {
                descr.cells.cell(x) == BlockStageCell::Wall
            }
            RowType::Bushes(s) => {
                outside_walls(x, s.path_descr.wall_width as i32)
            }
            RowType::StartingBarrier => {
                if let CrossyRulesetFST::RoundWarmup(_) = rule_state.fst {
                    // Whole row solid while barrier is up
                    true
                }
                else{
                    outside_walls(x, STANDS_WIDTH)
                }
            }
            RowType::Stands => {
                outside_walls(x, STANDS_WIDTH)
            },
            RowType::LobbyStands => {
                // @FIXME allow going around the top
                outside_walls(x, STANDS_WIDTH)
            }
            RowType::Lobby | RowType::LobbyRiverBankLower => {
                true
            }
            RowType::LobbyMain => {
                outside_walls(x, 1)
            }
            _ => false,
        }
    }

    pub fn wall_width(&self) -> Option<u32> {
        match &self.row_type {
            RowType::Path{wall_width} => Some(*wall_width),
            RowType::Bushes(s) => Some(s.path_descr.wall_width),
            _ => None,
        }
    }
}
