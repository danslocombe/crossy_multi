use super::*;
use crate::game::CoordPos;

fn grid_from_rows(rows : &[&str]) -> StageGrid {
    // rows top to bottom; local y 0 is the last given row (bottom).
    let height = rows.len() as i32;
    let mut grid = StageGrid {
        height,
        cells : vec![vec![BlockStageCell::Wall; STAGE_WIDTH as usize]; height as usize],
        blocks : Vec::new(),
    };
    for (top_row, text) in rows.iter().enumerate() {
        let y = height - 1 - top_row as i32;
        for (x, c) in text.chars().enumerate() {
            let cell = match c {
                '#' => BlockStageCell::Wall,
                '.' => BlockStageCell::Floor,
                ':' => BlockStageCell::NoBlock,
                '~' => BlockStageCell::Lava,
                'B' => BlockStageCell::Floor,
                _ => BlockStageCell::Wall,
            };
            grid.set(x as i32, y, cell);
            if c == 'B' {
                grid.blocks.push(CoordPos::new(x as i32, y));
            }
        }
    }
    grid
}

const ALL_ENTRY : [bool; STAGE_WIDTH as usize] = [true; STAGE_WIDTH as usize];

// 4 wall cols, 1 NoBlock, 10 Floor, 1 NoBlock, 4 wall cols.
const OPEN : &str = "####:..........:####";
const ENTRY : &str = "####::::::::::::####";
const BARRIER : &str = "####~~~~~~~~~~~~####";

#[test]
fn a_lava_bridge_is_required_to_cross() {
    let grid = grid_from_rows(&[
        ENTRY,
        OPEN,
        BARRIER,
        "####:....B.....:####",
        ENTRY,
    ]);
    assert_eq!(verify_stage_graph(&grid, &ALL_ENTRY), StageVerifyResult::Success);
}

#[test]
fn a_lava_barrier_with_no_blocks_is_unsolvable() {
    let grid = grid_from_rows(&[
        ENTRY,
        OPEN,
        BARRIER,
        OPEN,
        ENTRY,
    ]);
    assert_eq!(verify_stage_graph(&grid, &ALL_ENTRY), StageVerifyResult::Bad_DoesntReachEnd);
}

#[test]
fn a_trivial_stage_is_rejected() {
    let grid = grid_from_rows(&[
        ENTRY,
        OPEN,
        OPEN,
        OPEN,
        ENTRY,
    ]);
    assert_eq!(verify_stage_graph(&grid, &ALL_ENTRY), StageVerifyResult::Bad_Trivial);
}

#[test]
fn blocks_cannot_be_pushed_onto_no_block_floor() {
    // Bottom entry, block on Floor, NoBlock above it, Floor then top. Pushing the block up is blocked by NoBlock.
    let grid = grid_from_rows(&[
        ENTRY,
        OPEN,
        "####::::::::::::####",
        "####:....B.....:####",
        ENTRY,
    ]);
    let states = initial_states(&grid, &ALL_ENTRY);
    assert!(!states.is_empty());
    let state = states[0];
    let nexts = stage_transitions(&grid, &state);
    for next in nexts.iter() {
        for i in 0..next.block_count as usize {
            assert!(next.blocks[i] != tile_id(9, 2), "block moved into NoBlock");
        }
    }
}

#[test]
fn a_dead_block_state_is_rejected() {
    // The only block can be pushed sideways against the left wall, where it can never be pushed back (no NoBlock
    // moat in this hand-built map): that reachable dead state leaves the lava barrier unbridgeable, so Bad_Zork.
    let mut grid = grid_from_rows(&[
        ENTRY,
        OPEN,
        "#########~##########",
        "####............####",
        ENTRY,
    ]);
    grid.blocks.push(CoordPos::new(6, 1));
    assert_eq!(verify_stage_graph(&grid, &ALL_ENTRY), StageVerifyResult::Bad_Zork);
}
#[test]
fn generated_stages_verify_over_many_seeds() {
    let mut generated = 0;
    let mut successes = 0;
    for i in 0..80 {
        let rand = FroggyRand::new(0x1234 + i);
        let mut rows = Vec::new();
        let mut regions = Vec::new();
        if try_gen_block_stage(rand, RowId::from_y(0), &ALL_ENTRY, &mut rows, &mut regions) {
            generated += 1;
            assert!(!rows.is_empty());
            let height = rows.len() as i32;
            let mut grid = StageGrid {
                height,
                cells : vec![vec![BlockStageCell::Wall; STAGE_WIDTH as usize]; height as usize],
                blocks : Vec::new(),
            };
            for row in rows.iter() {
                if let RowType::BlockStage(descr) = &row.row_type {
                    let local_y = (row.row_id.0 - rows[0].row_id.0) as i32;
                    for x in 0..STAGE_WIDTH {
                        grid.set(x, local_y, descr.cells.cell(x));
                    }
                }
            }
            if let Some(def) = regions.first() {
                let bottom_y = rows[0].row_id.to_y();
                for i in 0..def.block_count as usize {
                    let p = def.initial_blocks[i];
                    grid.blocks.push(CoordPos::new(p.x, bottom_y - p.y));
                }
            }
            for row in rows.iter() {
                if let RowType::BlockStage(descr) = &row.row_type {
                    for x in 0..3 {
                        assert_eq!(descr.cells.cell(x), BlockStageCell::Wall, "stage side wall gap");
                        assert_eq!(descr.cells.cell(19 - x), BlockStageCell::Wall, "stage side wall gap");
                    }
                }
            }
            let result = verify_stage_graph(&grid, &ALL_ENTRY);
            if result == StageVerifyResult::Success {
                successes += 1;
            }
        }
    }
    assert!(generated > 0, "no stages generated");
    assert_eq!(generated, successes, "generated stages must verify");
}


// --- Runtime stage mechanics tests: a hand-built Map with one block stage at the bottom of round 1 ---

use crate::blocks::{ActiveBlockRegion, ActiveBlockRegions, BlockId, BlockMoveState, BlockSlot, BLOCK_PUSH_TICKS};
use crate::crossy_ruleset::{CrossyRulesetFST, GameConfig, RoundState};
use crate::events::{DeathCause, Event};
use crate::map::{BlockRegionDef, Map, MapRow, MapRound, RowObstacles};
use crate::player::{MoveState, PlayState};
use crate::sim::Sim;
use crate::{GameState, PlayerId, PlayerInputs, Pos};

const STAGE_BOTTOM_Y : i32 = 20;

fn local_world_pos(x : i32, local_y : i32) -> CoordPos {
    CoordPos::new(x, STAGE_BOTTOM_Y - local_y)
}

fn stage_map(grid : &StageGrid) -> Map {
    let mut map = Map::exact_seed(1);
    let mut rows = Vec::new();
    for local_y in 0..grid.height {
        let rid = RowId(local_y as u32);
        rows.push(MapRow {
            row : Row {
                row_id : rid,
                row_type : RowType::BlockStage(BlockStageDescr {
                    path_descr : PathDescr { wall_width : BLOCK_STAGE_WALL_WIDTH as u32 },
                    seed : 0,
                    y : rid.to_y(),
                    cells : grid.cells_row(local_y),
                }),
            },
            obstacles : RowObstacles::None,
        });
    }
    let mut initial_blocks = [CoordPos::new(0, 0); MAX_BLOCKS_PER_REGION];
    for (i, block) in grid.blocks.iter().enumerate() {
        initial_blocks[i] = local_world_pos(block.x, block.y);
    }
    let def = BlockRegionDef {
        index : 0,
        bounds : BlockRegionBounds {
            x_min : 0,
            x_max_exclusive : STAGE_WIDTH,
            y_min : STAGE_BOTTOM_Y - (grid.height - 1),
            y_max_exclusive : STAGE_BOTTOM_Y + 1,
        },
        initial_blocks,
        block_count : grid.blocks.len() as u8,
    };
    map.rounds.push(MapRound {
        seed : 1,
        round_id : 1,
        gen_state_wall_width : 0,
        rows,
        block_regions : vec![def],
    });
    map
}

fn stage_sim(grid : StageGrid, players : &[(i32, i32)], blocks : &[CoordPos]) -> Sim {
    let mut config = GameConfig::default();
    config.minimum_players = 1;
    config.block_stages = true;
    let mut state = GameState::new(config);
    state.rules_state.fst = CrossyRulesetFST::Round(RoundState { screen_y : 0, round_id : 1 });
    for (i, (x, y)) in players.iter().enumerate() {
        state = state.add_player(PlayerId(i as u8), Pos::new_coord(*x, *y));
    }
    for i in 0..players.len() {
        state.get_player_mut(PlayerId(i as u8)).unwrap().play = PlayState::Playing;
    }

    let mut slots = [BlockSlot::empty(); MAX_BLOCKS_PER_REGION];
    for i in 0..blocks.len() {
        slots[i] = BlockSlot { pos : blocks[i], move_state : BlockMoveState::Stationary };
    }
    let mut regions = [None; crate::blocks::MAX_ACTIVE_BLOCK_REGIONS];
    regions[0] = Some(ActiveBlockRegion {
        round_id : 1,
        region_index : 0,
        block_count : blocks.len() as u8,
        blocks : slots,
    });
    state.blocks = ActiveBlockRegions { regions };

    let map = stage_map(&grid);
    Sim::new(state, map)
}

fn press(id : u8, input : Input) -> PlayerInputs {
    let mut inputs = PlayerInputs::default();
    inputs.set(PlayerId(id), input);
    inputs
}

fn wait_collecting(sim : &mut Sim, ticks : u32, events : &mut Vec<Event>) {
    for _ in 0..ticks {
        sim.tick(PlayerInputs::default());
        events.extend(sim.events.iter().copied());
    }
}

fn has_block_bridged(events : &[Event]) -> bool {
    for e in events.iter() {
        if let Event::BlockBridged { .. } = e {
            return true;
        }
    }
    false
}

fn has_death(events : &[Event], player : PlayerId, cause : DeathCause) -> bool {
    for e in events.iter() {
        if let Event::Death { player : p, cause : c } = e {
            if *p == player && *c == cause {
                return true;
            }
        }
    }
    false
}

fn has_any_death(events : &[Event]) -> bool {
    for e in events.iter() {
        if let Event::Death { .. } = e {
            return true;
        }
    }
    false
}

fn player_pushed(events : &[Event], player : PlayerId, by : Option<PlayerId>) -> bool {
    for e in events.iter() {
        if let Event::Pushed { player : p, by : b, .. } = e {
            if *p == player {
                if let Some(by) = by {
                    if *b == by {
                        return true;
                    }
                }
                else {
                    return true;
                }
            }
        }
    }
    false
}

#[test]
fn a_block_pushed_into_lava_becomes_a_bridge_and_is_safe_to_walk_on() {
    let grid = grid_from_rows(&[
        ENTRY,
        OPEN,
        "####:....~.....:####",
        "####:....B.....:####",
        ENTRY,
    ]);
    let mut sim = stage_sim(grid, &[(9, STAGE_BOTTOM_Y)], &[CoordPos::new(9, STAGE_BOTTOM_Y - 1)]);
    let mut events = Vec::new();

    // p0 at local y0 pushes the block at local y1 up into the lava at local y2.
    sim.tick(press(0, Input::Up));
    events.extend(sim.events.iter().copied());
    wait_collecting(&mut sim, BLOCK_PUSH_TICKS + 2, &mut events);

    let block = sim.state.blocks.block(BlockId { round_id : 1, region_index : 0, slot : 0 }).unwrap();
    assert!(block.is_bridge());
    assert_eq!(block.pos, CoordPos::new(9, STAGE_BOTTOM_Y - 2));
    assert!(has_block_bridged(&events));

    // Wait for p0 to land on the block's old tile, then hop onto the bridge.
    for _ in 0..20 {
        let player = sim.state.get_player(PlayerId(0)).unwrap();
        if player.pos == Pos::new_coord(9, STAGE_BOTTOM_Y - 1) && player.can_move() {
            break;
        }
        sim.tick(PlayerInputs::default());
    }
    let mut walk_events = Vec::new();
    sim.tick(press(0, Input::Up));
    walk_events.extend(sim.events.iter().copied());
    wait_collecting(&mut sim, 12, &mut walk_events);

    let player = sim.state.get_player(PlayerId(0)).unwrap();
    assert_eq!(player.play, PlayState::Playing);
    assert_eq!(player.pos, Pos::new_coord(9, STAGE_BOTTOM_Y - 2));
    assert!(!has_any_death(&walk_events));
}

#[test]
fn walking_into_unfilled_lava_kills_with_lava() {
    let grid = grid_from_rows(&[
        ENTRY,
        OPEN,
        "####:....~.....:####",
        OPEN,
        ENTRY,
    ]);
    let mut sim = stage_sim(grid, &[(9, STAGE_BOTTOM_Y - 1)], &[]);
    let mut events = Vec::new();
    sim.tick(press(0, Input::Up));
    events.extend(sim.events.iter().copied());
    wait_collecting(&mut sim, 10, &mut events);
    let player = sim.state.get_player(PlayerId(0)).unwrap();
    assert_eq!(player.play, PlayState::Out);
    assert!(has_death(&events, PlayerId(0), DeathCause::Lava));
}

#[test]
fn a_block_pushes_a_player_one_tile_on() {
    let grid = grid_from_rows(&[
        ENTRY,
        OPEN,
        OPEN,
        OPEN,
        ENTRY,
    ]);
    let y = STAGE_BOTTOM_Y - 1;
    let mut sim = stage_sim(grid, &[(8, y), (10, y)], &[CoordPos::new(9, y)]);
    let mut events = Vec::new();
    sim.tick(press(0, Input::Right));
    events.extend(sim.events.iter().copied());
    let victim = sim.state.get_player(PlayerId(1)).unwrap();
    match victim.move_state {
        MoveState::Moving(moving) => assert_eq!(moving.target, Pos::new_coord(11, y)),
        MoveState::Stationary => panic!("victim was not pushed"),
    }
    assert!(player_pushed(&events, PlayerId(1), Some(PlayerId(0))));
    wait_collecting(&mut sim, 12, &mut events);
    assert_eq!(sim.state.get_player(PlayerId(1)).unwrap().pos, Pos::new_coord(11, y));
    assert_eq!(sim.state.blocks.block(BlockId { round_id : 1, region_index : 0, slot : 0 }).unwrap().pos, CoordPos::new(10, y));
}

#[test]
fn a_block_crushes_a_player_against_a_wall() {
    let grid = grid_from_rows(&[
        ENTRY,
        OPEN,
        OPEN,
        "####:....B.#...:####",
        ENTRY,
    ]);
    let y = STAGE_BOTTOM_Y - 1;
    let mut sim = stage_sim(grid, &[(8, y), (10, y)], &[CoordPos::new(9, y)]);
    let mut events = Vec::new();
    sim.tick(press(0, Input::Right));
    events.extend(sim.events.iter().copied());
    assert_eq!(sim.state.get_player(PlayerId(1)).unwrap().play, PlayState::Out);
    assert!(has_death(&events, PlayerId(1), DeathCause::Crushed));
    wait_collecting(&mut sim, 10, &mut events);
    assert_eq!(sim.state.blocks.block(BlockId { round_id : 1, region_index : 0, slot : 0 }).unwrap().pos, CoordPos::new(10, y));
}

#[test]
fn a_block_crushes_a_player_into_another_player_without_chaining() {
    let grid = grid_from_rows(&[
        ENTRY,
        OPEN,
        OPEN,
        OPEN,
        ENTRY,
    ]);
    let y = STAGE_BOTTOM_Y - 1;
    let mut sim = stage_sim(grid, &[(8, y), (10, y), (11, y)], &[CoordPos::new(9, y)]);
    let mut events = Vec::new();
    sim.tick(press(0, Input::Right));
    events.extend(sim.events.iter().copied());
    assert_eq!(sim.state.get_player(PlayerId(1)).unwrap().play, PlayState::Out);
    assert_eq!(sim.state.get_player(PlayerId(2)).unwrap().play, PlayState::Playing);
    assert_eq!(sim.state.get_player(PlayerId(2)).unwrap().pos, Pos::new_coord(11, y));
    assert!(has_death(&events, PlayerId(1), DeathCause::Crushed));
    assert!(!player_pushed(&events, PlayerId(2), None));
}

#[test]
fn a_block_pushes_a_player_into_lava_and_they_die_of_lava() {
    let grid = grid_from_rows(&[
        ENTRY,
        OPEN,
        OPEN,
        "####:....B.~...:####",
        ENTRY,
    ]);
    let y = STAGE_BOTTOM_Y - 1;
    let mut sim = stage_sim(grid, &[(8, y), (10, y)], &[CoordPos::new(9, y)]);
    let mut events = Vec::new();
    sim.tick(press(0, Input::Right));
    events.extend(sim.events.iter().copied());
    wait_collecting(&mut sim, 12, &mut events);
    assert_eq!(sim.state.get_player(PlayerId(1)).unwrap().play, PlayState::Out);
    assert!(has_death(&events, PlayerId(1), DeathCause::Lava));
}

#[test]
fn a_direct_player_push_into_a_wall_is_still_blocked() {
    let grid = grid_from_rows(&[
        ENTRY,
        OPEN,
        OPEN,
        "####:....B.#...:####",
        ENTRY,
    ]);
    let y = STAGE_BOTTOM_Y - 1;
    let mut sim = stage_sim(grid, &[(9, y), (10, y)], &[]);
    sim.tick(press(0, Input::Right));
    let attacker = sim.state.get_player(PlayerId(0)).unwrap();
    assert_eq!(attacker.pos, Pos::new_coord(9, y));
    assert_eq!(attacker.move_state, MoveState::Stationary);
    assert_eq!(sim.state.get_player(PlayerId(1)).unwrap().pos, Pos::new_coord(10, y));
    assert_eq!(sim.state.get_player(PlayerId(1)).unwrap().play, PlayState::Playing);
}

#[test]
fn map_generation_with_stages_produces_verified_stage_regions() {
    let mut found_stage = false;
    for i in 0..20 {
        let seed = format!("stages_audit_{}", i);
        let mut map = Map::new(&seed);
        map.generate_ahead_with_stages(1, -200, true);
        let mut y = 20;
        while y >= -200 + crate::map::GENERATE_AHEAD_ROWS {
            if let RowType::BlockStage(_) = map.get_row(1, y).row_type {
                found_stage = true;
                let regions = map.block_regions(1);
                assert!(!regions.is_empty());
                break;
            }
            y -= 1;
        }
        if found_stage {
            break;
        }
    }
    assert!(found_stage, "no block stages generated with block_stages on");
}

#[test]
fn generating_stages_in_steps_gives_the_same_map() {
    let top = -200;
    let mut at_once = Map::new("generate_stages_test");
    at_once.generate_ahead_with_stages(1, top + crate::map::GENERATE_AHEAD_ROWS, true);
    let mut in_steps = Map::new("generate_stages_test");
    let mut screen_y = 0;
    while screen_y >= top + crate::map::GENERATE_AHEAD_ROWS {
        in_steps.generate_ahead_with_stages(1, screen_y, true);
        screen_y -= 1;
    }
    let mut y = 20;
    while y >= top {
        let a = format!("{:?}", at_once.get_row(1, y).row_type);
        let b = format!("{:?}", in_steps.get_row(1, y).row_type);
        assert_eq!(a, b, "row {}", y);
        y -= 1;
    }
    assert_eq!(at_once.block_regions(1).len(), in_steps.block_regions(1).len());
}


