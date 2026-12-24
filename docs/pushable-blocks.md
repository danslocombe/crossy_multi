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
- The lobby prototype is built: one region in the lobby with a couple of blocks, so we can tune how pushing feels.
- The next milestone is race-round **block/lava stages**, designed below: pushable floor + no-block floor + walls +
  lethal lava, blocks bridging lava, and player -> block -> player two-stage pushes that can crush a player into a
  wall.
- Still out of scope: blocks pushing blocks (multi-block chains), larger multi-player push chains, special block
  types, blocks pushing through non-stage race rows (roads/rivers/ice).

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


## Block/lava stages (next milestone)

A stage is a section of race rows, generated like an ice section, but with pushable blocks, walls, two kinds of
floor and lava. It is generated and verified as a whole before its rows are added to the map.

### Tile types

A stage is a grid of static cells:

```rust
enum BlockStageCell {
    Wall,     // blocks players and blocks
    Floor,    // players walk; blocks can be pushed onto it
    NoBlock,  // players walk; blocks cannot be pushed onto it
    Lava,     // lethal to players until a block fills it
}
```

- **Floor** is normal block-pushable ground.
- **NoBlock** is walkable by players (and players can be pushed onto/off it), but a block push into it is blocked as
  if it were a wall. It is a level-design tile, **not** an automatic moat around every wall: the generator uses it
  around the outer boundary and selectively to funnel blocks or remove bad candidates.
- **Wall** is static solid for both players and blocks.
- **Lava** is static in the map, but filled dynamically in `GameState`. Unfilled lava is lethal to players; a block
  pushed into it is consumed and becomes a **bridge** there. Once bridged, the tile is safe, walkable floor for
  players and blocks.
- **Interior crush walls have `Floor` directly beside them (no NoBlock moat)**, so a block can push a player into
  the wall and kill them. A block that gets pushed adjacent to an interior wall may be stuck along that wall's axis;
  that is allowed only if the stage verifier still says every reachable block/bridge layout can reach the exit.

There is no third floor type. `Floor`, `NoBlock` and `Lava` (plus dynamic bridges) cover the mechanics.

### Map representation

A stage gets a new row type alongside `IcyRow` and a region in the existing `MapRound.block_regions` container:

```rust
RowType::BlockStage(BlockStageDescr {
    path_descr,
    seed,
    y,
    cells: BlockStageCells { // e.g. BitMap per row
        walls,
        no_block,
        lava,
        // remaining columns are Floor
    },
})
```

- `MapRound::generate_to_y` calls `try_gen_block_stage(rand, row_id_0, entry_open, rows, block_regions)` in the
  same feature branch as ice (or its own branch). Like ice, it generates a candidate, verifies it, and only pushes
  rows + a `BlockRegionDef` (bounds + initial block positions) on success; on timeout it falls back to a normal
  path row.
- New `Map::block_stage_cell(round_id, pos) -> Option<BlockStageCell>`.
- `Row::solid` for `BlockStage`: `Wall` cells are static solid on the map. `Floor`, `NoBlock` and `Lava` are left
  non-solid in the map; dynamic passability comes from the block/bridge state.
- On success the generator narrows the path wall width above the stage enough that the verified top-row exit
  columns are open upward, as ice does.
- `open_columns` for a `BlockStage` row returns non-wall, non-lava cells for any following section check. Stages
  should not be generated directly next to another stage/ice/river section, like the existing ice rule.

### Dynamic state: blocks and bridges

Extend a block slot to also represent a consumed block that bridged lava:

```rust
enum BlockSlotState {
    Block { pos : CoordPos, move_state : BlockMoveState },
    Bridge { pos : CoordPos },
    // slots past block_count unused
}
```

- Stable identity stays `(round_id, region_index, slot_index)`; a block keeps its slot when it becomes a bridge.
- A piece is either a movable block or a bridge, so `MAX_BLOCKS_PER_REGION` bounds blocks + bridges together.
- `block_at`/block occupancy only considers `Block` slots, never `Bridge`.
- `tick_moving` needs `map` + `rules_state`: when a moving block lands on an unfilled `Lava` cell it becomes a
  `Bridge` at that tile; landing on `Floor`/an existing bridge leaves it a stationary `Block`.
- Add `Event::BlockBridged { block, at }` for the client's sound/effect when a block fills lava. Everything remains
  inside `GameState`, so rollback/checksums/late-join snapshots carry bridges with no new network message.

### Lava is lethal

- An unfilled `Lava` tile is not solid on the map; players can hop into it, and it can be a push destination. On
  landing on unfilled lava the player dies (`DeathCause::Lava`, functional JSON cause `"lava"`), like landing in
  river water.
- A bridged lava tile is safe floor. The death check (`kill_cause`) therefore needs the active block/bridge state,
  not just `Map`; this applies to walking, being pushed and bot `should_kill` checks.
- Walking into lava kills as well as being pushed into it (same as river water). A block pushed into empty lava
  bridges it instead.

### Two-stage pushes: player -> block -> player, and crushing

Add `DeathCause::Crushed`. Crushing is purely a **block** consequence: existing direct player -> player pushes keep
their current behaviour (blocked by walls/round edges).

When player A hops into block K at tile `X` with direction `d`:

1. K's destination `Y = X + d` must be a legal block destination: `Floor`, an existing bridge, or empty `Lava`
   (where K becomes a bridge). `Wall`, `NoBlock`, outside bounds or another block block the push.
2. If `Y` contains a stationary `Playing` player B, K pushes B on to `Z = Y + d`:
   - `Z` is walkable (`Floor`, `NoBlock`, bridge): B is pushed into `Z` (using the normal pushed-player movement);
     K moves into `Y`, A into `X`.
   - `Z` is unfilled `Lava`: B is pushed into the lava and dies of `Lava` when they arrive (like being pushed into
     water); K moves into `Y`, A into `X`.
   - `Z` is a `Wall`, outside the stage, another block, or another `Playing` player: B is crushed and dies
     (`DeathCause::Crushed`); K still moves into `Y`, A into `X`. No further chain: **if Z has another player, that
     player is unaffected and only B is crushed.**
3. If `Y` contains a moving player or anything not pushable as above, the block push is blocked (start simple;
   revisit moving victims later).
4. Determinism: players still step in `PlayerIdMap` bucket order. The first player in that order resolves a push
   (including its victim/crush) before the next player steps; a second player pushing the same block that tick sees
   it moving and is blocked.
5. Events: `BlockPushed` for K, `Pushed` for B if pushed, `Death` with `Lava`/`Crushed` for B when killed.

Dead players become `Out` as with other deaths; the block layout transition (`K: X -> Y`, A lands on `X`) is the
same as if `Y` had been an empty pushable tile, which keeps the puzzle verifier simple.

### Stage generation and the "unbreakable" graph verifier

Add `core/src/map/block_stage.rs`, analogous to `icy.rs`. A stage candidate has a small grid (e.g. interior width
10-14, height 5-9, 1-3 blocks, plus lava/walls/NoBlock) and is verified before use:

**State.** A state is:

- positions of the remaining blocks,
- positions of bridges (filled lava),
- the player's reachable walking component, canonicalised by its minimum walkable tile (walking around without
  pushing is free and reversible).

Walkable for the solving player: `Floor`, `NoBlock`, bridges, or not blocks/walls/unfilled lava. `NoBlock` is
walkable; `Lava` only when bridged; blocks occupy their tile (and moving blocks their target, in the live sim).

**Start and goal.** Initial states are the player components reachable from the rows below's `entry_open` columns
on the bottom row (generator ensures entry cells are clear). Goal: the player's component contains a walkable
top-row cell whose column is open upward. Like ice, the stage must be solvable from every entry component.

**Transitions.** For each block and direction, if the tile behind the block is walkable and in the player's current
component:

- destination `Floor`/existing bridge and not occupied by another block -> block moves there;
- destination unfilled `Lava` and not occupied -> block is consumed and becomes a bridge there;
- destination `Wall`/`NoBlock`/outside/occupied by a block -> illegal.
- the player ends on the block's old tile; recompute their walkable component.

Two-stage pushes and deaths do not add new block layouts: K still ends on `Y` when Y was occupied by a victim, so
the graph above covers all reachable block/bridge states.

**Checks** (reject or mutate candidate unless all pass):

1. Solvable: every initial entry state can reach a goal (Start -> Goal).
2. **Unbreakable:** every state reachable from the initial states can still reach a goal. Compute reverse
   reachability from goal states over the reachable graph; any reachable state not marked is a dead end (e.g. a
   block stuck/lost, a bridge in the wrong place, player trapped) -> reject/mutate. Deaths from lava/crushing are
   player consequences, not unreachable-exit states (the solver treats unfilled lava as impassable, so a dead
   player can't solve it).
3. Not trivial: reject stages that need zero pushes (like ice's Bad_Trivial check); optionally require at least one
   lava/block interaction.

**Generation loop.** Use deterministic `FroggyRand::subrand`, bounded iterations like `try_gen_icy_section`:
generate a random grid (outer boundary walls + selective NoBlock, interior walls sometimes adjacent to Floor for
crush spots, Floor/NoBlock/Lava patches, blocks on Floor), verify; on `Bad_DoesntReachEnd` open things up / mutate,
on dead-end `Bad_Zork` reject or add an escape, on `Bad_Trivial` add obstacles/blocks; fall back to a path row after
timeout. The state graph is small (small grid, <=4 pieces), stored in compact bitsets and BTreeMap/BTreeSet/BFS
similar to `IcyGraph`.

### Client / presentation

- Draw `BlockStage` rows from the map: `Floor` checker/ground, distinct `NoBlock` tile (so players can read where
  blocks won't go), walls (`block`/tree placeholder), `Lava` (hot animated/palette tile), and bridges (cooled/filled
  block look).
- Blocks and bridges are drawn from `Client::view()`, as now; `BlockBridged` gets a sound/effect reaction.
- Functional JSON: `DeathCause::Lava` -> `"lava"`, `DeathCause::Crushed` -> `"crushed"`; `block_push` already there,
  add bridge event if useful.

### Tests for the stage milestone

- Core verifier tests on ASCII grids: solvable/safe, unsolvable, dead-end/zork, trivial, `NoBlock` blocking block
  pushes but not players, lava bridge required, interior-wall crush spots.
- Core mechanics tests: block pushed into lava becomes a bridge and is safe to walk on; walking/pushed into unfilled
  lava kills with `Lava`; two-stage player -> block -> player pushes into free tile, into lava (victim dies `Lava`),
  into wall/block/another player (single victim dies `Crushed`, no chain); direct player -> player into wall remains
  blocked; deterministic ordering; rollback/checksum round-trip with bridges and deaths.
- Generation audit test like `ice_sections_can_be_crossed`: over many seeds, every generated block stage verifies
  `Success` and has at least one block/lava; stepwise vs at-once map generation stays identical.
- Functional scene crossing a block stage in a round (once a stable seed/stage exists) and a rollback harness case
  with blocks/bridges/chain pushes.


## Stage implementation status

Built (prototype, behind `GameConfig::block_stages`, off by default; console `block_stages on` in a local game):

- `core/src/map/block_stage.rs`: `BlockStageCell` / `BlockStageDescr` rows, a region-registered stage generator
  with the state-graph verifier (`verify_stage_graph`), and tests for the verifier, generated stages and runtime
  mechanics in `core/src/map/block_stage/tests.rs`.
- `RowType::BlockStage` and `Map::block_stage_cell`; `MapRound::generate_to_y` adds a stage branch when
  `block_stages` is on, registers its `BlockRegionDef`, and narrows the path wall width above it.
- `BlockSlot` supports `BlockMoveState::Bridge` for a block consumed into lava; `BlockBridged` event; landing on an
  unfilled `Lava` turns a moving block into a bridge.
- `DeathCause::Lava` (walking or being pushed into unfilled lava) and `DeathCause::Crushed` (block pushes a player
  into a wall/outside stage/block/another player, single victim only). Direct player-player pushes into walls are
  still blocked.
- Client draws placeholder stage tiles (wall sprite, NoBlock tint, orange/red lava) and bridges/blocks from the view.
- Rollback `VERSION` bumped to 5; no new network message fields (all state is in `GameState`).
- Scene `blocks` (`goto blocks`) starts round 1 with `block_stages` on, on a seed whose first screen has a stage
  (`seed blocks12`).
