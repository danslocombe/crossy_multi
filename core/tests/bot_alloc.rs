// Bots think (nearly) without allocating: a counting allocator around every BotSearch::think over ten seconds of a
// round with two bots, every imperfection on. A guide rather than a rule, so a handful are allowed; it catches
// allocating per node or per search. (Its own test binary, since the allocator is global.)

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crossy_multi_core::bot::{Bot, BotParams, BotSearch, TickRange};
use crossy_multi_core::crossy_ruleset::{CrossyRulesetFST, GameConfig};
use crossy_multi_core::timeline::{Timeline, TICK_INTERVAL_US};
use crossy_multi_core::{PlayerId, PlayerInputs, Pos};

struct CountingAllocator;

static COUNTING : AtomicBool = AtomicBool::new(false);
static ALLOCATIONS : AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout : Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr : *mut u8, layout : Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr : *mut u8, layout : Layout, new_size : usize) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL : CountingAllocator = CountingAllocator;

#[test]
fn thinking_does_not_allocate() {
    // The allocator does count.
    COUNTING.store(true, Ordering::Relaxed);
    let boxed = std::hint::black_box(Box::new(1u64));
    COUNTING.store(false, Ordering::Relaxed);
    drop(boxed);
    assert!(ALLOCATIONS.swap(0, Ordering::Relaxed) > 0, "the counting allocator didn't count");

    let mut config = GameConfig::default();
    config.bypass_lobby = true;

    let mut timeline = Timeline::from_seed(config, "survey9");

    // With every imperfection on, so their paths are covered too.
    let mut params = BotParams::default();
    params.hop_gap = TickRange { min : 2, max : 12, n : 2 };
    params.hazard_hop_gap = TickRange { min : 0, max : 4, n : 2 };
    params.hesitate_chance = 0.1;
    params.hesitate = TickRange { min : 20, max : 60, n : 2 };
    params.car_margin_tiles = 0.3;
    params.mistake_chance = 0.05;
    params.mistake_max_ticks = 6;
    params.kill_reward = 100 * crossy_multi_core::bot::SCORE_PER_TICK;
    params.threat_per_tick = 2 * crossy_multi_core::bot::SCORE_PER_TICK;
    params.threat_reach_per_tick = crossy_multi_core::bot::SCORE_PER_TICK;

    let mut bots = Vec::new();
    for i in 0..2u8 {
        let id = PlayerId(i + 1);
        timeline.add_player(id, Pos::new_coord(5 + i as i32 * 2, 10));
        bots.push(Bot::new(id, params));
    }
    let mut search = BotSearch::new();

    let mut searched = 0;
    // ~600 ticks to start the round (the bots don't think in the lobby), then 600 of it.
    for _ in 0..(600 + 600) {
        let mut inputs = PlayerInputs::new();
        for bot in bots.iter_mut() {
            COUNTING.store(true, Ordering::Relaxed);
            let input = search.think(bot, timeline.top_state(), &timeline.map);
            COUNTING.store(false, Ordering::Relaxed);
            inputs.set(bot.player_id, input);
            if search.last.expanded > 0 {
                searched += 1;
            }
        }
        timeline.tick(Some(inputs), TICK_INTERVAL_US);
    }

    assert!(searched > 0, "the bots never searched");
    assert!(!matches!(timeline.top_state().rules_state.fst, CrossyRulesetFST::Lobby { .. }), "never left the lobby");
    const ALLOWED : usize = 16;
    let allocations = ALLOCATIONS.load(Ordering::Relaxed);
    assert!(allocations <= ALLOWED, "thinking allocated {} times in {} searches", allocations, searched);
}
