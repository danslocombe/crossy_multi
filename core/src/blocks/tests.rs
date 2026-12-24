use super::*;
use crate::crossy_ruleset::GameConfig;
use crate::events::Event;
use crate::game::{PlayerInputs, Pos};
use crate::map::Map;
use crate::player::MOVE_TICKS;
use crate::sim::Sim;
use crate::{Input, PlayerId};

fn lobby_sim(players : &[(i32, i32)]) -> Sim {
    let mut state = crate::game::GameState::new(GameConfig::default());
    for (i, (x, y)) in players.iter().enumerate() {
        state = state.add_player(PlayerId(i as u8), Pos::new_coord(*x, *y));
    }
    Sim::new(state, Map::new(0))
}

fn press(id : u8, input : Input) -> PlayerInputs {
    let mut inputs = PlayerInputs::default();
    inputs.set(PlayerId(id), input);
    inputs
}

fn set_blocks(sim : &mut Sim, positions : &[CoordPos]) {
    let mut blocks = [BlockSlot::empty(); MAX_BLOCKS_PER_REGION];
    for i in 0..positions.len() {
        blocks[i] = BlockSlot { pos : positions[i], move_state : BlockMoveState::Stationary };
    }
    let mut regions = [None; MAX_ACTIVE_BLOCK_REGIONS];
    regions[0] = Some(ActiveBlockRegion {
        round_id : 0,
        region_index : 0,
        block_count : positions.len() as u8,
        blocks,
    });
    sim.state.blocks.regions = regions;
}

fn block_slot(sim : &Sim, slot : u8) -> BlockSlot {
    sim.state.blocks.block(BlockId { round_id : 0, region_index : 0, slot }).unwrap()
}

fn wait_for_player(sim : &mut Sim, id : PlayerId) {
    for _ in 0..MOVE_TICKS + 4 {
        if sim.state.get_player(id).unwrap().can_move() {
            return;
        }
        sim.tick(PlayerInputs::default());
    }
    panic!("player {:?} never could move", id);
}

fn wait_for_block(sim : &mut Sim, slot : u8) {
    for _ in 0..BLOCK_PUSH_TICKS + 4 {
        if !block_slot(sim, slot).is_moving() {
            return;
        }
        sim.tick(PlayerInputs::default());
    }
    panic!("block {} never stopped", slot);
}

#[test]
fn a_hop_into_a_block_pushes_it() {
    let mut sim = lobby_sim(&[(4, 10)]);
    set_blocks(&mut sim, &[CoordPos::new(4, 11)]);

    sim.tick(press(0, Input::Down));

    assert_eq!(sim.events, vec![
        Event::Hop { player : PlayerId(0), from : Pos::new_coord(4, 10), to : Pos::new_coord(4, 11), pushing : None },
        Event::BlockPushed {
            block : BlockId { round_id : 0, region_index : 0, slot : 0 },
            by : PlayerId(0),
            from : CoordPos::new(4, 11),
            to : CoordPos::new(4, 12),
        },
    ]);
    let player = sim.state.get_player(PlayerId(0)).unwrap();
    match player.move_state {
        crate::player::MoveState::Moving(moving) => assert_eq!(moving.target, Pos::new_coord(4, 11)),
        _ => panic!("player didn't hop into the block's old tile"),
    }
    match block_slot(&sim, 0).move_state {
        BlockMoveState::Moving { target, .. } => assert_eq!(target, CoordPos::new(4, 12)),
        _ => panic!("block didn't start moving"),
    }

    wait_for_block(&mut sim, 0);
    assert_eq!(block_slot(&sim, 0).pos, CoordPos::new(4, 12));
}

#[test]
fn a_block_cannot_leave_its_region() {
    // The lobby region is x 2..6, y 10..14. Push the block left from x 4 to x 2, then it can't go to x 1.
    let mut sim = lobby_sim(&[(5, 11)]);
    set_blocks(&mut sim, &[CoordPos::new(4, 11)]);

    sim.tick(press(0, Input::Left));
    wait_for_block(&mut sim, 0);
    wait_for_player(&mut sim, PlayerId(0));
    assert_eq!(block_slot(&sim, 0).pos, CoordPos::new(3, 11));

    sim.tick(press(0, Input::Left));
    wait_for_block(&mut sim, 0);
    wait_for_player(&mut sim, PlayerId(0));
    assert_eq!(block_slot(&sim, 0).pos, CoordPos::new(2, 11));

    let before = block_slot(&sim, 0).pos;
    let player_before = sim.state.get_player(PlayerId(0)).unwrap().pos;
    sim.tick(press(0, Input::Left));
    assert_eq!(block_slot(&sim, 0).pos, before);
    assert_eq!(sim.state.get_player(PlayerId(0)).unwrap().pos, player_before);
    let mut block_pushed = false;
    for event in sim.events.iter() {
        if let Event::BlockPushed { .. } = event {
            block_pushed = true;
        }
    }
    assert!(!block_pushed);
}

#[test]
fn a_block_is_blocked_by_another_block_or_player() {
    // Another block on the destination.
    let mut sim = lobby_sim(&[(4, 10)]);
    set_blocks(&mut sim, &[CoordPos::new(4, 11), CoordPos::new(4, 12)]);
    sim.tick(press(0, Input::Down));
    assert_eq!(sim.state.get_player(PlayerId(0)).unwrap().pos, Pos::new_coord(4, 10));
    assert_eq!(block_slot(&sim, 0).pos, CoordPos::new(4, 11));

    // A player on the destination.
    let mut sim = lobby_sim(&[(4, 10), (4, 12)]);
    set_blocks(&mut sim, &[CoordPos::new(4, 11)]);
    sim.tick(press(0, Input::Down));
    assert_eq!(sim.state.get_player(PlayerId(0)).unwrap().pos, Pos::new_coord(4, 10));
    assert_eq!(block_slot(&sim, 0).pos, CoordPos::new(4, 11));
}

#[test]
fn a_moving_block_blocks_its_current_and_target_tiles() {
    let mut sim = lobby_sim(&[(4, 10)]);
    set_blocks(&mut sim, &[CoordPos::new(4, 11)]);
    sim.tick(press(0, Input::Down));
    // Now the block is moving from (4, 11) to (4, 12).
    let state = sim.state.clone();
    assert!(state.blocks.block_id_at(CoordPos::new(4, 11)).is_some());
    assert!(state.blocks.block_id_at(CoordPos::new(4, 12)).is_some());
    assert!(state.blocks.block_id_at(CoordPos::new(4, 13)).is_none());
}

#[test]
fn two_players_pushing_the_same_block_are_deterministic() {
    // Player 0 hops down into the block's tile, player 1 hops left into it in the same tick. Player 0 steps first
    // (bucket order) and pushes it; player 1 sees it moving and is blocked.
    let mut sim = lobby_sim(&[(4, 10), (5, 11)]);
    set_blocks(&mut sim, &[CoordPos::new(4, 11)]);
    let mut inputs = PlayerInputs::default();
    inputs.set(PlayerId(0), Input::Down);
    inputs.set(PlayerId(1), Input::Left);
    sim.tick(inputs);
    let mut pushed_by_0 = false;
    for event in sim.events.iter() {
        if let Event::BlockPushed { by, .. } = event {
            if *by == PlayerId(0) {
                pushed_by_0 = true;
            }
        }
    }
    assert!(pushed_by_0);
    match block_slot(&sim, 0).move_state {
        BlockMoveState::Moving { target, .. } => assert_eq!(target, CoordPos::new(4, 12)),
        _ => panic!("block didn't move"),
    }
    assert_eq!(sim.state.get_player(PlayerId(1)).unwrap().pos, Pos::new_coord(5, 11));
}

#[test]
fn leaving_the_band_drops_a_region_and_reentering_starts_from_its_layout() {
    use crate::crossy_ruleset::{CrossyRulesetFST, RoundState};

    let mut sim = lobby_sim(&[(5, 11)]);
    set_blocks(&mut sim, &[CoordPos::new(4, 11)]);
    sim.tick(press(0, Input::Left));
    wait_for_block(&mut sim, 0);
    assert_eq!(block_slot(&sim, 0).pos, CoordPos::new(3, 11));

    // Move the simulation's screen far away: the lobby region leaves the band and is dropped.
    sim.state.rules_state.fst = CrossyRulesetFST::Round(RoundState { screen_y : 200, round_id : 0 });
    sim.state.blocks.sync_to_band(&sim.map, &sim.state.rules_state);
    assert_eq!(sim.state.blocks.count(), 0);

    // Back on the lobby screen, it comes back with its map definition's initial layout.
    sim.state.rules_state.fst = CrossyRulesetFST::start();
    sim.state.blocks.sync_to_band(&sim.map, &sim.state.rules_state);
    assert_eq!(sim.state.blocks.count(), 1);
    assert_eq!(block_slot(&sim, 0).pos, CoordPos::new(4, 11));
    assert_eq!(block_slot(&sim, 1).pos, CoordPos::new(5, 12));
}
