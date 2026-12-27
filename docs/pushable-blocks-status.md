# Pushable blocks: current state (end-of-day notes)

Branch `pushable-blocks`, pushed to `origin/pushable-blocks` (up to `92e8691`). Design/plan: `docs/pushable-blocks.md`. Chosen art direction for the block/lava stages: Identity 3 ("Runaway Compost Flare") in `docs/biome-concepts/`, build-out plan in `docs/fire-biome.md`.

## What is built and working

Core gameplay (`core/src/blocks.rs`, `map/block_stage.rs`, `game.rs`, `player.rs`, `crossy_ruleset.rs`,
`events.rs`):

- Fixed block regions in `MapRound.block_regions`, with active regions in `GameState.blocks` (bounded slots,
  synced to the screen band from simulation state, dropped when offscreen, reset from map initial layout if
  re-entered).
- Lobby prototype: one region in the lower-left of `LobbyMain` with two blocks.
- Race block/lava stages:
  - `RowType::BlockStage` with `Wall`, `Floor`, `NoBlock`, `Lava` cells; separate `MapRound.block_regions`
    container, generated as sections like ice.
  - `try_gen_block_stage` builds a candidate grid, verifies it with a state graph (blocks + bridges + player
    walkable component), and only adds rows/region on `Success`.
  - Verifier checks solvable from entry, every reachable state can still reach the top exit (`Bad_Zork` rejects
    dead ends), and rejects trivial stages. Generation mutates/retries on failure and falls back to a path row.
  - `BlockSlot` supports `BlockMoveState::Bridge` (block consumed into lava); landing a moving block on unfilled
    `Lava` creates a bridge and emits `BlockBridged`.
  - `DeathCause::Lava`: walking or being pushed into unfilled lava kills. `DeathCause::Crushed`: player ->
    block -> player two-stage push where the victim's destination is a wall/outside stage/block/another player
    kills the single victim (no further chain). Victim pushed into lava dies of `Lava`; pushed to a free tile
    moves. Direct player -> player pushes into walls remain blocked.
  - Deterministic player-order resolution; events `BlockPushed`, `BlockBridged`, `Pushed`, `Death`.
  - Rollback `VERSION` bumped to 5; block state is in `GameState`, so checksums, `Timeline` replay and late-join
    `Welcome` snapshots carry it automatically. No new network messages.

Prototype gate and scenes:

- `GameConfig::block_stages` (`bool`, default **false**) turns race stage generation on/off.
- Console command `block_stages on|off` (local only, like `invincible`).
- Scene `windows/tests/scenes/blocks.rtt` (`goto blocks`): seed `blocks12`, enables `block_stages`, starts round 1
  via `command block_stages on` + `command start_round 2` (so generation sees the flag), stage rows 0..5 on the
  first screen.
- Existing fixed-seed maps/tests/bots are unchanged while the flag is off. **Before making stages default-on**:
  teach bots / update affected seed expectations and re-record as needed.

Client presentation (currently placeholder/themed in `windows/src/client.rs`):

- Stage ground uses `RowColorsConfig.stage_0` / `stage_1` (`windows/config/style.ini`).
- `BlockStageColorsConfig` in `style.ini`: `no_block_0` / `no_block_1` (alternating checker), wall/block/bridge
  colours, lava colours. Walls, pushable blocks, bridges, lava (animated), and small rock props are code-drawn so
  they look distinct from the starting-gate `block` sprite.
- `NoBlock` tiles have small rocks as biome props: `PropsConfig.stage_rock_chance` in
  `windows/config/entities.ini`, 6 code-drawn rock variants (`client::draw_stage_rock`, `Prop::draw` handles
  `sprite == "rocks"`).
- Generator keeps outer side walls intact on top/bottom stage rows; top/bottom rows are `NoBlock` inside the side
  walls, so blocks cannot be stranded on them. (Fixed earlier gap bug.)
- Current hand-tuned palette is in `windows/config/style.ini` (user tuning committed in `8779f52`/`06ca690`).

Tests already passing:

- `cargo test --manifest-path core/Cargo.toml` (incl. block stage verifier/mechanics/lobby block tests; also
  stepwise vs at-once map generation with stages and side-wall/no-gap assertions)
- `cargo test --manifest-path rollback/Cargo.toml` (incl. timeline block-push replay)
- `cargo test --manifest-path windows/Cargo.toml --no-default-features` (incl. `blocks` scene test)
- `python -m unittest discover -s windows/tests/functional -p "test_blocks.py"` and full functional suite
- `goto blocks` captures verified with `scenes.py`.

## Art / theming exploration (for tomorrow)

The current biome is functional but "ugly"; we asked Gemini 4 Neon (via pi harness with the scenery screenshots)
for art directions. None of these are implemented yet — just concepts/mockups.

Screenshots used:
- `tmp/scenes/gemini2_screen/blocks/go.screen.png`
- `ice/go.screen.png`, `snow_walk/on_ice_20.screen.png`, `rivers/go.screen.png`,
  `road_hop/lane2_15.screen.png`, `grass_walk/side.screen.png`, `lobby/go.screen.png` (same folder)

Gemini response files and mockups in `tmp/biome_mockups/` (ignored scratch, not committed):
- `gemini_response.txt` + `lava_biome_concepts.html` + `tile_sheet.svg` — first pass: Basalt Forge critique
  (cool slate floor, warm blocks, recessed lava lip, 3/4 extruded walls, distinct bridge) + alternative palette.
- `gemini_response2.txt` + `lava_biome_directions_2.html` + `biome_directions_2_tiles.svg` — Bayou Bog
  (swamp/crocs), Sunken Toad Temple, Tidepool Jetty. Creator liked Bog but thought colours not distinct enough;
  Temple too fantasy; beach not quite fitting.
- `gemini_response3.txt` + `lava_biome_directions_3.html` + `biome_directions_3_tiles.svg` — interior mundane
  elevated to ridiculousness: Deep-Fryer Diner, Spin-Cycle Laundromat, 9-to-5 Cubicle Farm.
- `gemini_response4.txt` + `lava_biome_directions_4.html` + `biome_directions_4_tiles.svg` — exterior mundane
  elevated to ridiculousness: Roadworks Riot (molten tar, hi-vis crates, Jersey barriers), Allotment Meltdown
  (terracotta brick, sky-blue seed crates, emerald fertilizer bog), Festival Mud-Pit (teal trackway, pink roadie
  flight-cases, chocolate mud, purple/yellow marquee walls).

Guiding theme to keep using for art/level concepts: **"mundane things elevated to a level of ridiculousness"**,
cheeky cozy party-game tone, distinct hue/value territory per biome at 160×160, calm low-noise walkable grids,
3/4 walls with bright top cap + dark front face, hazards with recessed dark bank lip, crisp dark outlines on
interactive blocks.

## Open questions / next steps

1. Pick a final art direction (or combine ideas) for the block/lava biome and implement it in
   `style.ini` + `client.rs` drawing/props. The candidates in `tmp/biome_mockups/` are the main reference.
2. Tune generator variety/threat: current generator is structured around a lava/wall barrier row with blocks
   below; interior crush walls only appear on taller stages and are rare. Decide how much threat from interior
   walls/crushing vs lava pushes we want, and how frequent stages should be.
3. Decide whether stages stay a prototype flag or become default-on; before flipping default:
   - teach bots about block stages (their search/path field currently doesn't solve them),
   - check/update fixed-seed functional scenes and projection expectations,
   - consider stage frequency by distance/biome structure.
4. Consider follow-ups: active-band/max-region limits for many stages, rollback harness scenario for stage
   blocks/bridges/deaths, functional scene actually crossing/pushing through a stage, possible block sink splash
   effect / `draw_bloom_prepass` lava glow, stage props tuning (`stage_rock_chance` etc.).

## Branch / commits

- `pushable-blocks` @ `92e8691`, tracking `origin/pushable-blocks`.
- Recent commits: plan, lobby pushes, stage design, stage implementation/verifier/mechanics, `blocks` scene,
  theming + NoBlock/rocks tuning.
- Untracked storepage/`ducks_pc.md`/web-server files were already there before this work; left alone.


## Fire biome presentation (branch `fire-biome`)

Started the build-out from `docs/fire-biome.md` (chosen Identity 3, Runaway Compost Flare):

- Client/config renamed to the fire biome: `FireBiomeColorsConfig` in `windows/src/fire_biome.rs`,
  `RowColorsConfig.fire_biome_0/1` in `style.ini`; old `BlockStageColorsConfig`/`stage_0/1` keys gone.
- Tiles drawn in `fire_biome.rs`: pale flagstone path (`Floor`), dark furrowed vegetable beds
  (`NoBlock`) with crop props (`fire_veg`, 6 variants), hedgerow/chicken-wire walls, animated fire
  trench with recessed top lip, teal iron crates and sunken ember-ringed bridges.
- `PropController` spawns `fire_veg` crops on beds (`PropsConfig.fire_biome_veg_chance`) and runner-bean
  cane frames on walls (`fire_biome_bean_chance`); old stage rock props removed.
- Ambient `FireMote` particles (rising embers, drifting soot) spawn off visible fire cells in
  `PropController::tick` keyed by tick/row/x, config in `ParticlesConfig` (`effects.ini`), ticked
  in `EntityManager` and pruned in `Client::tick`.
- Still to do: bunting/runner-bean planters second step, optional road-air-style smoke/heat fluid
  field, bloom prepass fire glow, visual tuning against captures.

Cleaner basis after review (`gemini_response7.txt`): flat path/bed checkerboards, solid quiet
hedgerows with merged bottom faces, sparse muted crop/runner-bean props, and a layered fire tile
with proper heat hierarchy. Effects pass (smoke/heat field, bloom, extinguish puff on pushing a
crate onto a flame) is next.

Block/bridge art changed from the teal iron crate to a plump hessian compost sack with a green sprout label; the bridge is the flattened smothered compost/sack crossing.

Fire biome steady-state foliage added: rope-based leafy veg clumps on beds and runner-bean vines on side hedges (`FireBiomeFoliage`).

Fire air fluid sim added (`fire_air.rs` + shared `air_field.rs`): row-band smoke/temperature grids over visible fire stages, smoke bands and heat shimmer, shared solver with road air.

Fire/smoke look pass: traveling-wave flame tongues drawn after heat shimmer, smooth smoke shader, smoke jet/fall/turbulence and field-advected FireMotes.

Accepted smoke/motes/flow basis. Next: iterate flames away from flat sinusoidal columns toward layered fire tongues.

Flames iterated: layered per-pixel curling tongues (red/orange/yellow depth layers + white-hot core) instead of flat sinusoidal columns.
