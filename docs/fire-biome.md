# Fire biome (allotment) visual build-out

Builds on the pushable-block prototype (`docs/pushable-blocks.md` and
`docs/pushable-blocks-status.md`) and the chosen art direction **Identity 3: Runaway Compost
Flare** from `docs/biome-concepts/allotment_fire_directions_6.html`.

The goal is that the biome reads at a glance with no rules explained:

- pale stone **pathways** = walkable, pushable-block surface;
- dark tilled **allotment beds** = walkable, but blocks cannot be pushed onto them;
- roaring **fire trench** = lethal until bridged by a pushed block;
- flame/soot particles announce the biome as you scroll into it, like snowflakes announce ice.

Core mechanics stay as they are. This is a client presentation/art pass, plus a new ambient
particle system.

## Naming

Call the themed presentation the **fire biome** throughout the client and config so the intent is
obvious:

- Rename the client presentation `BlockStageColorsConfig` -> `FireBiomeColorsConfig` and its
  accessor/config registration accordingly.
- Rename the row palette keys `stage_0`/`stage_1` -> `fire_biome_0`/`fire_biome_1` in
  `RowColorsConfig` / `style.ini`.
- Put fire-biome-only rendering, props, particles and config in a new
  `windows/src/fire_biome.rs` (or add to it as the theme grows), keeping generic core names
  (`RowType::BlockStage`, `BlockStageCell`, `DeathCause::Lava`, `BlockMoveState::Bridge`) as the
  mechanics underneath. No core/serialization changes are needed for the art pass.

If a later rename of the core `BlockStage`/`Lava` names is wanted, do it separately from the art
change so rollback/None network format and existing tests are not disturbed unnecessarily.

## Tile grammar and mapping

| Core cell | Fire biome read | Notes |
| --- | --- | --- |
| `Floor` | Flagstone/brick **pathway** | Pale, hard, gridded slabs. Blocks slide and push here. |
| `NoBlock` | Dark tilled **vegetable bed** | Walkable by toads, blocks cannot enter. Rich dark soil, furrows, crops. |
| `Lava` (unfilled) | **Fire trench** | Recessed dark lip, animated red/orange/yellow flames, soot/ember particles. |
| `Lava` (filled) | **Sunken iron crate bridge** | Teal iron crate dropped flat, ember collar around it. |
| `Wall` | **Hedgerow + chicken wire / timber** | 3/4 wall with bright top cap and 2px dark front face. |
| Pushable block | **Weathered allotment-teal iron crate** | 1px dark outline, handles/rivets, clearly fireproof. |
| Bridge | **Sunken iron plate / crate** | Same teal metal, ringed by glowing ember seam. |

Palette baseline from Identity 3 (use named PICO-8 colours/lerps only, no hex):

```ini
[RowColorsConfig]
fire_biome_0 = lerp(BEIGE_TREE, DARKGREY, 0.24)   # Sun-bleached Cotswold flag A
fire_biome_1 = lerp(BEIGE, DARKGREY, 0.32)        # Warm sandstone flag B

[FireBiomeColorsConfig]
no_block_0   = lerp(BROWN, DARKGREY, 0.44)        # Straw-mulched veg bed A
no_block_1   = lerp(BROWN, BLACK, 0.46)           # Rich turned soil B
wall_base    = lerp(GREEN, DARKGREY, 0.56)        # Summer hedgerow / chicken wire
wall_light   = lerp(BEIGE, BROWN, 0.44)           # Timber fence posts
wall_dark    = lerp(BLACK, DARKGREY, 0.35)        # 2px dark fence base
block_base   = lerp(SEA, DARKGREY, 0.48)          # Weathered allotment-teal iron
block_light  = lerp(GRASS, WHITE, 0.45)           # Painted metal top lip
block_dark   = BLUE                               # Crisp 1px dark outline
bridge_base  = lerp(DARKGREY, SEA, 0.32)          # Sunken teal iron plate
bridge_light = lerp(GREY, GRASS, 0.35)            # Sunken metal rim
bridge_ember = ORANGE                             # Warm ember collar
lava_0       = RED                                # Roaring dry-straw fire
lava_1       = ORANGE                             # Golden compost flames
lava_glow    = YELLOW                             # Leaping straw sparks
```

These are starting points to tune in `style.ini` against captures; keep the row/bed contrast high
and the fire hues separate from the cool teal pushable crates.

## Steps

### 1. Config rename + palette swap

- Rename the client config/struct/table keys as above and update `windows/config/style.ini`.
- Set defaults to Identity 3's palette, keeping values in config rather than hard-coded.
- Confirm hot reload (`set`/`get`, config files) and that `config::init_config_watcher` registers
  the renamed config.
- No visual geometry changes yet beyond colours: capture the current `blocks` scene, apply, and
  check every tile is still readable at 160x160.

### 2. Make pathway vs allotment bed unmistakable

This is the priority readability fix.

- **Floor/pathway:** draw calm flagstones — rectangular slab seams/mortar lines, alternating
  `fire_biome_0/1`, low visual noise. Hard, pale, regular.
- **NoBlock/vegetable bed:** draw dark tilled soil with furrows/bed edges and a slightly broken
  edge against the path. No block can enter it; toads can still walk over it.
- **Wall:** hedgerow/chicken-wire and timber-post look per Identity 3, keeping the existing 3/4
  top-cap + 2px dark front face so it matches hedges elsewhere in the game.
- **Block:** teal iron crate with a crisp 1px dark outline, handle/rivets, flat metal top — reads
  as a heavy fireproof object.
- **Bridge:** sunken teal iron plate/crate with an ember seam so a filled hazard clearly shows
  "safe to cross".
- **Fire:** replace the current checker lava with animated flame tongues/shapes (multi-frame code
  drawing or small sprite sheet) over a dark recessed trench lip. Bright red/orange/yellow with
  visible motion; keep it clearly sunken like river banks.
- Draw order: ground/path/bed, then fire/lava, then bridges, blocks and props, still through the
  existing view/committed split (no state reads at draw time).

### 3. Fire-biome props and foliage

- Remove the old rock props on `NoBlock` for this biome (or leave `stage_rock_chance = 0` and
  replace with themed props).
- Add **vegetable patch props** on `NoBlock` cells: cabbages, leeks, carrot/onion tops, rhubarb,
  marrows, strawberries. Spawn deterministically per visible row as it appears (same scheme as
  `PropController::generate_foliage`, seeded from seed/round/row), drawn in the fire-biome module
  and pruned when offscreen. Keep density/tuning in config.
- Add **runner-bean cane frames** (bamboo/cane A-frames with green leaves, scarlet flowers and
  hanging pods) as taller bed/wall-edge props. They can start sparse in this step and become the
  featured second-step prop.
- Keep props visual-only, deterministic, and out of the way of player readability.

### 4. Ambient fire/soot announcer particles

Follow the ice biome's `Snowflake` pattern in `windows/src/entities.rs` (spawned per visible
`IcyRow` in `PropController::tick`, ticked in `tick_visuals`, pruned with the camera):

- Add a fire-biome particle kind (embers/soot flecks, maybe a mix: tiny bright `YELLOW`/`ORANGE`
  embers rising and drifting, dark `DARKGREY`/`BLACK` soot flakes falling/sweeping).
- In `PropController::tick`, for each visible `BlockStage` row containing unfilled fire cells, spawn
  particles with deterministic `FroggyRand` and config chances (`FireBiomeParticlesConfig` or
  fields on `FireBiomeConfig`); spawn across the row/hazard cells so the biome announces itself
  as it comes into view.
- Tick motion in `tick_visuals`: embers rise/sway/fade, soot drifts sideways/falls; lifetimes and
  spawn rates bounded by config. Prune dead particles with the rest in `Client::tick`.
- Draw over the row ground (and consider ember emitters in `draw_bloom_prepass` so fire glow shows
  in screen captures), with no writes in `draw`.
- Optional stretch once the base particles look good: a small road-air-style fluid field local to
  the fire trench, carrying smoke and heat shimmer across neighbouring tiles; reuse the
  `road_air.rs` pattern rather than blocking the main art pass on it.

### 5. Second-step imagery: bunting + runner-bean planters

After the ground/fire read is solid:

- Add village-fete **bunting** strung between posts/over a stage's top edge, styled like the
  flies arena's bunting (red/yellow/sea/white flags, slight sway); keep it above entities and
  non-blocking.
- Flesh out **runner-bean planters/cane frames** as a signature structure (e.g. along bed edges,
  stage sides or top), with pods/flowers as part of the fire-biome prop set.
- Both should be config-tweakable (chances/density/colours) and remain visual-only.

### 6. Verification and docs

- Add/refresh a scene showing the fire biome clearly (existing `blocks.rtt` / `goto blocks`, or a
  dedicated `fire_biome.rtt`) and check captures with `scenes.py run ... --tag before/after` and
  `--screen` where bloom/glow matters.
- Confirm determinism: capture output at different ticks-per-frame matches; props/particles use
  `FroggyRand` keyed off seed/round/row/tick, never frame draw state.
- Run `cargo test --manifest-path core/Cargo.toml`,
  `cargo test --manifest-path windows/Cargo.toml --no-default-features`, and the functional
  suite; core tests should not need changes unless something genuinely mechanical changes.
- Update `docs/pushable-blocks-status.md`, `docs/biome-concepts/README.md` and `AGENTS.md`
  (config list / fire biome notes) as the implementation lands.

## Explicitly not in this pass

- Making block stages default-on (`GameConfig::block_stages` stays off until bots and seeded
  expectations are updated).
- Teaching bots about block stages or generator frequency/threat tuning.
- Rollback harness new scenarios (state/network format unchanged).
- Steam/publish-specific work.

## Effects progress

First effects slice landed:
- `FireMote` now has rising **embers**, drifting **soot** and rising pale **smoke puffs**, all spawned off
  visible fire cells (`ParticlesConfig` in `effects.ini`).
- **Bloom:** fire cells (unbridged) and embers draw warm additive glow in `Client::draw_bloom_prepass`
  (`BloomConfig.fire_glow_*` in `rendering.ini`).
- **Extinguish burst:** `BlockBridged` in `reactions.rs` spawns a deterministic puff of pale smoke,
  sparks and soot at the bridged tile (`entities::create_extinguish`, `extinguish_*` config).
- Still next: road-air-style smoke/heat fluid field, fuller runner-bean planters and bunting.

## Foliage steady state

Replaced the static `fire_veg` / `fire_beans` props with `FireBiomeFoliage` (`windows/src/fire_biome.rs`),
built on the same `GrassStalk` / `RopeWorld` setup as the grass and riverbed weeds:

- Leafy vegetable clumps grow on a seeded subset of `NoBlock` bed tiles (`FireBiomeFoliageConfig` in
  `effects.ini`): 3-5 rope stalks per clump, muted green-to-tip gradient, swaying in the rolling breeze
  and brushed/dragged by passing players, shoved on landing.
- Runner-bean frames grow only along the side-wall columns: a cane stalk plus 2-3 fanning vines with
  small muted red flower and green pod pixels.
- Rows are created when visible and dropped offscreen like `GrassField`; drawn behind entities (after
  ground, before players). Static prop paths for fire biome were removed from `entities.rs` / `entities.ini`.

## Fire air fluid sim

Added a row-band fluid sim over visible fire stages (`windows/src/fire_air.rs`) sharing the solver, field
textures and shaders with road air via new `windows/src/air_field.rs`:

- `AirField`: velocity, scalar (road fumes / fire smoke), temperature, pressure and stable-fluids step
  (buoyancy, vorticity, velocity self-advection, pressure projection, scalar/temperature advection, damping),
  plus world-rectangle cell queries/drag/add/drag_round/push_out.
- `AirRenderer` / `HazeShader` / `FumesShader`: shared field textures and shader uniforms for `road_air.fs` and
  `heat_haze.fs`; road air and fire air each own an `AirRenderer` (shaders + ground target).
- `FireBiomeAirState` keeps one `AirField` per visible contiguous `BlockStage` run, with `rows_above`/`rows_below`
  air margins; it is made when the stage comes on screen and dropped when it leaves. Unbridged `Lava` cells emit
  smoke/heat per tick (`is_bridged` stops them after a block bridges the tile); rolling wind, buoyancy, vorticity,
  player hop drag and landing push mirror road air. Smoke draws in bands before entities and heat shimmers the
  ground over the fire stage rows via `Client::draw_heat_prepass`.
- Config: `[FireBiomeAirConfig]` in `effects.ini`.

## Fire/smoke look pass

- **Flames** are no longer a per-tile checker texture: `draw_fire_flames_tile` in `fire_biome.rs` draws 1px
  columns of layered red/orange/yellow with two travelling waves in global x, so tongues lick upward smoothly
  and connect across tiles. Flames draw after the heat shimmer (so the shimmer doesn't jitter them), extend a few
  pixels above the top rim on the top row, and skip bridged cells. Bloom glow on fire cells flickers slightly per
  tick.
- **Smoke** uses a new soft shader `resources/shaders/fire_smoke.fs` (smooth density/alpha ramps instead of road
  air's solid bands, with a little warm tint near heat). The fire air grid now covers 8 air rows above the stage;
  fire cells emit smoke/heat plus an upward jet (`fire_jet`), cooled smoke sinks (`smoke_fall`, held up by
  `smoke_heat`), and there is ambient vertical turbulence (`turbulence`) plus stronger vorticity for eddies.
  `FireMote` particles are also carried by the field velocity (`FireBiomeAirState::advect_motes`).
- Tuned from probe captures of a stage at mid-screen (`tmp/scenes/fire_air_probe6/` and `fire_air_probe_final/`):
  wind `0.001` (slow drift), buoyancy `0.02`, smoke_keep `0.985`, temperature_keep `0.95`, smoke_fall `0.008`,
  vorticity `0.85`, turbulence `0.0015`; shimmer reduced to `shift_px = 2.5`, `wave_speed = 0.16`.
- Note: `blocks` scene at tick 1 has the fire row at the very top edge of the screen, so most of its plume rises
  off-screen there; a climbing probe shows the full plume.

## Status check (accepted steady-state look)

The creator likes the current motes + flow + smoke:
- `FireMote` particles (embers/soot/smoke puffs, field-advected) and the fire air flow/plume read well.
- Soft `fire_smoke.fs` shader, jet + buoyancy + cooled-smoke fall + turbulence/vorticity is the accepted smoke basis.
- Next iteration is the **flames themselves**: the current 1px-column travelling-wave fill still reads as a flat
  two-dimensional sinusoidal ribbon; needs a more fire-like layered/tongue silhouette.

## Flame iteration

Replaced the flat per-column travelling-wave flames with a layered per-pixel flame field in
`fire_biome::draw_fire_flames_tile`:
- Three depth layers: red back (tall), orange mid, yellow front (short), each computed per pixel from
  swaying, tapering noise lobes in global x with its own phase/speed, so tongues lean, curl, taper to
  points and overlap each other; a few white-hot pixels sit low in the front layer.
- Top-row flames still lick a few pixels above the rim, drawn after the heat shimmer and skipped on
  bridged cells; bloom glow flickers per cell.
- Checked with probe captures at a mid-screen stage: `tmp/scenes/fire_flame_probe1/start_16/170/180_zoom.png`.
