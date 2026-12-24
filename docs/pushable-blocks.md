# Pushable blocks (prototype plan)

Prototype branch: `pushable-blocks`.

From `docs/brainstorm.md` / `docs/next-steps.md`: pushable blocks are liked, starting in the lobby and later
reused by a biome (Block Bridge / lava fields). `origin/lava` (Dec 2024) has a rough start (`LavaRow`,
`PushableBlock`) but made blocks fake `PlayerState`s (`hack_actually_a_block`), polluting rules and networking. We
are not porting that; we take the idea and build blocks as first-class core state.

## Scope for the prototype

- A fixed set of **block regions** defined by the map. Each region has a fixed maximum of `MAX_BLOCKS_PER_REGION`
  blocks that belong to it and must stay inside its bounds.
- A region is only tracked while it's in the active band around the screen; once it's offscreen its state is
  dropped.
- First: one region in the lobby with a couple of blocks, so we can tune how pushing feels.
- Race-round regions (lava/path sections) come after the lobby works; the data model is designed for them now.
- Out of scope for v1: pushing blocks into lava/water to make paths, chain-pushing blocks, blocks pushing players,
  blocks falling/drowning, special block types.

## Networking / rollback model

Blocks are **derived state**, not a new network input:

- Peers already exchange only player inputs (`rollback/src/message.rs`). A block push is an outcome of a player's hop
  input, simulated identically on every peer by `core`.
- Block state lives in `GameState`, so it is automatically:
  - included in `rollback::checksum` (FNV of bincode `GameState`) for desync detection;
  - included in `Welcome.state` (the full confirmed `GameState` snapshot sent to a late joiner, plus all inputs since
    that frame);
  - kept in `Timeline`'s per-frame state history, so correcting an input and replaying re-simulates the same block
    push.
- No new `Message` kind or field. The seed is already shared (joining machines start with the same map seed, and
  `Map` derives the static region definitions from it). `Welcome` needs no separate block payload — the `GameState`
  snapshot carries the active regions and their current block positions. Bump `VERSION` in `rollback/src/message.rs`
  because `GameState`'s bincode layout changes.
- Core emits `Event::BlockPushed` as an output-only event (regenerated on replay, never sent), like player pushes.

## Map data model: a separate region container

Regions are **not** a `RowType`. A region spans several rows and can sit over lobby rows, path rows, or later a
lava/biome section, so it belongs in its own collection per round alongside `rows`.

In `core/src/map/mod.rs`:

```rust
pub const MAX_BLOCKS_PER_REGION : usize = 4; // prototype value

pub struct BlockRegionBounds {
    pub x_min : i32,
    pub x_max_exclusive : i32,
    pub y_min : i32,
    pub y_max_exclusive : i32,
}

pub struct BlockRegionDef {
    // Index within this round's regions. Stable for the round; also the region's identity.
    pub index : u16,
    pub bounds : BlockRegionBounds,
    // Initial layout, in tile coords, deterministic from seed/round.
    pub initial_blocks : [CoordPos; MAX_BLOCKS_PER_REGION],
    pub block_count : u8,
}
```

`MapRound` gains `block_regions : Vec<BlockRegionDef>` next to `rows`. Generators register a region when they emit
the rows it covers:

- `generate_lobby` adds the lobby region (a rectangle over part of `LobbyMain`).
- Later, a race row/section generator (e.g. a lava field or a special path stretch) adds a region over its rows after
  pushing them. No `RowType` needs a block list, and row collision stays row-only.

`Map` exposes read-only queries by round, e.g. `block_regions(round_id)`, `block_region(round_id, index)`, and a
band query (`block_regions_in_band(round_id, y_min, y_max)`). Region defs are static per round, generated
deterministically with the map ahead of the screen (`GENERATE_AHEAD_ROWS`), and are never sent over the network.

Bounds are half-open tile rectangles. Block destinations must satisfy `bounds.contains(pos)`, so blocks can never
leave their region. The bounds are independent of the rows' own walls/solids; a block checks both.

## Dynamic state and lifecycle

In `GameState` (e.g. a new `blocks.rs`):

```rust
pub struct BlockSlot {
    pub pos : CoordPos,
    pub move_state : BlockMoveState, // Stationary | Moving { remaining_ticks, target }
}

pub struct ActiveBlockRegion {
    pub round_id : u8,
    pub region_index : u16,
    pub blocks : [BlockSlot; MAX_BLOCKS_PER_REGION],
    pub block_count : u8,
}

// Fixed-size active set, so state is bounded regardless of how far the round has been climbed.
pub struct ActiveBlockRegions {
    pub regions : [Option<ActiveBlockRegion>; MAX_ACTIVE_BLOCK_REGIONS],
    // or fixed slots with a count/active marker
}
```

- Stable block identity is `(round_id, region_index, slot_index)` (`BlockId`), so a block can move and stay the same
  block for events and drawing.
- Blocks are `CoordPos` only (never on logs/lillipads).

### Active band and dropping offscreen regions

- A region is active when its bounds intersect the simulation's active row band around
  `rules_state.fst.get_screen_y()` (some margin above and below the visible screen). The band is computed in core
  from simulation state, **never from the client camera**.
- `GameState::simulate_mut` syncs active regions deterministically at the start of a tick (using the current rules
  state/screen), with the margin chosen so a region is active before any player can reach it. Round/scene changes
  sync again so the new round's regions are initialized.
- On entering the band: copy the region's `BlockRegionDef.initial_blocks` into a free active slot. On leaving the
  band (or on a round/scene change): clear the slot — the region is no longer tracked.
- If a region ever re-enters the band, it starts again from its initial layout. In a race the screen only moves up so
  this is normally just a scene change (e.g. back to the lobby); rollback restores old states from `Timeline`
  snapshots instead of re-entering.
- The band margin and spacing of generated regions must keep the number of simultaneously active regions within
  `MAX_ACTIVE_BLOCK_REGIONS`; assert this when generating or check deterministically in debug builds.

### Push rules

- `StepContext` gets the active block state (alongside `player_states`), so `PlayerState::step` / `try_move` can test
  blocks just like `Playing` players.
- A player hopping into a stationary block's tile tries to push it one tile in the hop direction. The push succeeds
  only if the destination:
  - is inside the block's region bounds;
  - is not solid on the map (using the raw row solid test, not `Map::solid`'s dev `invincible` bypass);
  - is not occupied by a `Playing` player (standing or moving to it) or any block.
  If the push succeeds, the block starts moving to the destination on the same tick the player starts hopping into
  the block's old tile. If not, the player's hop is blocked, like a blocked player push.
- A moving block blocks both its current tile and its target tile (same occupancy idea as players' `occupied`), and
  cannot be pushed again until it stops. One tile per push, no chain pushes.
- Deterministic ordering: players step in `valid_ids()` order. If two players push the same block on the same tick,
  the first one in that order pushes it and the second sees it moving/occupied and is blocked. Make that explicit in
  the code/comment, not accidental.
- Emit `Event::BlockPushed { block : BlockId, by : PlayerId, from : CoordPos, to : CoordPos }`. Sounds/particles are
  client reactions like other events.

### Constants to pick in code (core, not config)

- `MAX_BLOCKS_PER_REGION`, `MAX_ACTIVE_BLOCK_REGIONS`, band margins.
- Block push duration in ticks (same order as `MOVE_TICKS` / `PUSHED_MOVE_TICKS`).
- Lobby prototype region bounds and initial block positions (a couple of blocks in `LobbyMain`), avoiding the join
  spawn square (`x 7..12, y 7..12`), the ready zone/raft area and outfit switcher spawn area where practical.
  Spawn placement must still avoid landing a player on a block if regions overlap it.

## Client

- Draw blocks from `Client::view()` (predicted present, so pushing feels immediate and rolls back like players) and
  read region defs/round from `Client::map()` / state. No client-side block state.
- For the prototype, draw a simple placeholder block (sprite or box) at the interpolated position from `pos` and
  `move_state`; add a sound/dust reaction when `Event::BlockPushed` is fired (policy: same speculative/committed
  handling as pushes/hops).

## Tests to add with the prototype

- Core unit tests (sibling tests file): push one block, blocked by wall/solid tile, blocked by region edge, blocked
  by another block, blocked while block is moving, two players pushing the same block order, blocks block player
  movement, active region activation/deactivation/reset, state serialization round-trip.
- Rollback tests: block state is included in `checksum`; `Timeline` rollback/replay of a push; late join `Welcome`
  snapshot carries active block state.
- Windows functional scene + test (`windows/tests/scenes/push_blocks.rtt`, `test_blocks.py`): two lobby players push
  blocks around and are blocked at the region edge.
- Later: rollback harness scenario with peers pushing blocks in the lobby, and a mid-round region entering/leaving
  the active band.

## Open points to settle while implementing

- Exact lobby region rectangle and block start positions (after checking the lobby layout and spawn/ready zone).
- Exact active-band margins and how many active regions the band permits with the chosen race region spacing.
- Whether blocks should persist in the lobby across a whole session (current thought: yes while in the lobby; they
  reset to the initial layout whenever the lobby region is re-entered after a race round).
