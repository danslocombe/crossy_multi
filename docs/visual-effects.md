# Visual effects: Animal Well style polish

Modern effects laid over the existing pixel art: the air, water and foliage reacting to what moves through them. Prioritised from the brainstorm (December 2026). Related: `polish_notes.md`, `docs/brainstorm.md`.

## Ground rules

- **The base look stays.** The darkness experiment (shading the scene away from the players) was tried and removed: it fought the bright, readable board. Effects here are local, mostly additive, and driven by movement, not changes to the whole scene.
- **Readability first.** Nothing draws over players or cars in a way that hides them; effects sit under entities or are faint and brief.
- **Visual only.** Nothing feeds back into `core`. Randomness comes from `FroggyRand` keyed off ticks and positions, so captures with a fixed `--seed` and `--input-file` repeat frame for frame.
- **Drawing doesn't change state.** Animation and spawning go in `tick_visuals` (or `Client::tick`), never in `draw`.
- **Config, not constants.** Every tunable goes in an ini struct, so it can be tuned live.

## What we already have

- **Bloom** (`windows/src/bloom.rs`, on by default, `set bloom off`): a light target, blur and `composite.fs` hookup ported from Crunda. Crowns are the one emitter. Glows only show on screen, not in framebuffer captures.
- **Water reflections** (`reflection.rs`): a mirrored band under the top edge of each river.
- **Rope and cloth sim** (`rope.rs`): curtains, flag and sail. `Force` is an enum with only `Constant`.
- **Particles as entities**: dust, bubbles, snowflakes and crowns in `entities.rs`, ticked in `tick_visuals`.
- **Sprite outlines** (`sprites.rs`): outline textures for every frame, used for the sail cutout.

Bloom is **on by default** (decided December 2026), so glints and glowing bugs can rely on it. They should still read without it; bloom adds the glow.

## Shared groundwork

Several items need the same pieces. Build them with the first item that needs them, not up front.

- **Hooks for player events.** Hop start and death (with cause) are already handled in `PlayerLocal::tick` (dust on hop, `kill_animation`); landing is when a move finishes there. Effects should spawn from the same places.
- **Where the logs are.** Lily pads and logs are recreated from `map.get_lillipads` every tick, so they have no stable identity. Wakes and ripples have to come from positions plus the river row's direction and speed, not from per-log state.
- **A wind field.** A cheap CPU wind (slow `FroggyRand` noise plus gusts pushed out by passing cars) that motes, bugs and grass sample. The existing `tick_wind` for the cloth is the seed of this. Later, the fluid sim (item 8) could replace it behind the same interface.

## Priorities

Items 1 and 2 are built; `docs/river-water.md` has where that work is at.

### 1. River ripples and splashes

**Status: in** (`water.rs`, `water.fs`): a CPU wave grid over the river rows drawn as crest, trough and foam pixels; landings, hops, drownings and log wakes push it. Splashes only when getting on or off a log or the raft. The river is drawn as an underwater layer (checker, weeds, fish) seen through the surface: it wobbles sideways with the reflection band, bends with the ripples, and fades towards a deep blue away from the banks, with the far bank's shadow and a lighter shallow edge at the near bank; darker patches drift with the river's current on top. Droplets were tried and removed (pale specks that looked out of place). Not yet: glints.

The river reacts to everything touching it.

- **Ripples**: expanding rings (1px, fading) when a player lands on a log or lily pad, when someone drowns, and where logs meet the water.
- **Splashes**: droplet particles on drowning and on hard landings, alongside the existing bubbles.
- **Log wakes**: foam pixels trailing behind each moving log, and small ripples breaking off its ends, so even an empty river moves.
- **How**: ripple and droplet entities like dust and bubbles. Wakes spawn per tick from log positions and the row's flow direction, keyed off tick and position. Ripples draw after the water and its reflection band, before logs and players.
- **Effort**: small to medium. Sets up the particle patterns everything else uses.
- **Open**: should ripples bend the reflection band (a distortion term in `mirror.fs`), or stay simple rings? Start with rings.

### 2. River glints, motes and riverbed life

**Status: riverbed life in** (`river_life.rs`): fish shadows that wander, flee splashes and rise; water striders that skate and ripple; weed ribbons streaming with the current. Not yet: glints, midges.

Make the water feel deep and inhabited.

- **Glints**: occasional sparkle pixels on the water that catch bloom, more of them in the reflection band.
- **Motes**: midge swarms and drifting seeds just above the water, moving on the wind field.
- **Riverbed life**: shadows of fish gliding under the surface, weeds swaying with the current, water striders skating near the banks. Drawn under logs at low contrast so they never read as hazards.
- **How**: entities spawned per river row as it scrolls on, keyed off the row's y. Glints are bloom emitters.
- **Effort**: small per creature; the wind field makes motes work.
- **Open**: how busy can a river get before it hurts readability? Tune with a density setting.

### 3. Critters fleeing from players

Bushes and trees come alive when a player hops into or past them.

- Bugs, butterflies, moths and the odd bird burst out of bush and tree tiles when a player lands next to them, scatter, then settle. Fireflies in the lobby glow with bloom.
- **How**: on landing, look at the neighbouring tiles (`Bushes` rows, wall trees, foliage props). Spawn critter entities with a flee velocity away from the player, then steer them on the wind field. Port Crunda's `butterfly_motes.rs` for the drifting and settling.
- **Effort**: medium.
- **Open**: should critters remember being disturbed (a bush empties until the round ends)? It's a nice touch, but per-tile state for the round.

### 4. Heat shimmer over roads

**Status: in** (`road_air.rs`, `road_air.fs`, `heat_haze.fs`, `RoadAirConfig` in `effects.ini`): a small CPU fluid
sim per road (stable fluids, a grid per road block plus a margin of air, made as the road comes on screen). Cars
are moving bodies that shove the air and leave eddying wakes, and blow exhaust (fumes, heat, a jet); players push
it as they hop and puff it out on landing; hot air rises. The fumes draw in solid bands by density, under the cars
and players; the temperature bends the ground over the road (the ground drawn into its own target and drawn back
shifted). Tried and dropped: blending the last frame back over the road (greyed it into sludge); a heat-only grid
(the shimmer without the air moving); dithered and smoothly transparent fumes (the banded look shipped); fumes
over the cars (hid them).

- A slight wobble (sub-pixel, scanline by scanline) over road rows only, stronger when the screen is calm.
- **How**: either a pass in `Client::draw` that redraws the road rows with per-line offsets, or a road mask passed to `composite.fs`. The framebuffer pass keeps it pixel-crisp and in captures; try that first.
- **Effort**: small.
- **Open**: should cars be shimmered too, or only the road surface? The road only is likely more readable.

### 5. Grass from Crunda

Tufts of grass that bend as players hop past and cars whoosh by.

**Status**: first pass done. `windows/src/grass.rs` (`GrassStalk`, `GrassField`, `GrassConfig`): patches on `Path`
rows, a rolling breeze, players part them and flatten them on landing, cars sweep them. The restoring force is
Crunda's `up_force` along each stalk's rest direction, and pushes are applied to nodes directly rather than as
`Force` variants. The pinned-rope `@FIXME` is left alone. Scene: `grass_walk`. Open: grass on other plain rows
(the lobby, the start area), depth against players (grass always draws under them), and cost (about 0.6ms a tick
in a debug build).

- **How**: port `core/src/simulation/grass.rs` (stalks as rope chains with fixed roots) onto grass rows and foliage props. It needs:
  - **A restoring force to stay upright.** Crunda's stalks stand up with an `up_force` along the planet normal. In top-down Road Toads, "upright" means springing back to a rest pose: give each node a rest offset from its root and pull towards it.
  - **Push forces.** Bring back `InverseSquare` (and maybe a swept capsule like Crunda's `SweptForce`) as `Force` enum variants, for players landing and cars passing.
  - The rope sim's `@FIXME` (pinned ropes only correct half the stretch per pass) matters here, because every stalk hangs off a pinned root. Decide whether to fix it first.
- **Effort**: medium. The rope sim is already ported.
- **Riverbed plants** (done, first pass: `grass.rs`, weeds in `river_life.rs`): the same system under the water: weeds rooted on the riverbed that sway with the water's motion (the height grid's slope or velocity as a force on the stalks), drawn into the underwater layer so they wobble and fade with depth like everything else down there. This is option 4 for river depth (a real riverbed instead of only the checker); it's how the grass port could start.
- **Open**: how many stalks a screen can carry. Tufts per tile are probably enough, not a field.

### 6. Gooey gore

Deaths leave metaball splats: blobs that merge, wobble and slowly settle, instead of single sprites.

**Status: first pass in** (`windows/src/gore.rs`, `gore.fs`, `GoreConfig`; scene `gore_splat`; `set gore off`).
Blood red, a splat per corpse lasting as long as it does, sprayed along the lane on a road. Drawn as a field target
(soft bumps added, then thresholded) rather than Crunda's per-quad point list, so splats merge. Not yet: a setting
in the pause menu, skin-coloured goo, cars smearing it into tyre tracks, footprints.

- **How**: Crunda's `metaball.fs` (used for gas and thought bubbles) as a small render pass: corpse and splat particles drawn as soft circles into a target, thresholded into a gooey shape in the skin's colour, drawn under entities.
- **Effort**: medium.
- **Open**: how strong. There's a `flashing` setting already; gore may want its own toggle.

### 7. Fluid sim (design first)

**Status: partly in, over roads only.** `road_air.rs` is a small CPU fluid sim per road (stable fluids, a grid per
road plus a margin of air): cars are moving bodies with exhaust, players push it, hot air rises; it draws the fumes
and drives the heat shimmer (item 4). A screen-wide air field (motes, grass, cloth, mist) is still the open question
below; the per-road grid is a template for it.

Animal Well's signature: an air field that everything visibly moves in. Map it out before building anything.

- **What Crunda has**: `client/src/fluid_sim.rs` and `fluid_advect.fs` / `fluid_render.fs`. It's a GPU velocity field (curl noise plus deflection by displacers) with density, and particles driven by reading the field back to the CPU. The read-back uses async PBOs (`pbo_readback_*`), which are already in Road Toads' `raylib-sys` fork.
- **Questions to answer in the design**:
  - **Resolution and extent.** Screen-sized at 160px or coarser? It also has to scroll with the camera.
  - **Inputs.** Cars as moving displacers, hops as puffs, wind gusts, the raft.
  - **Outputs.** Motes and critters (instead of the CPU wind field), grass, cloth, smoke and exhaust, maybe a visible density layer (mist over rivers, dust on roads).
  - **Repeatable captures.** GPU read-back is a frame behind and may differ between machines. Is a fixed-seed capture still identical run to run on one machine? If not, keep a CPU path for tests.
  - **Cost.** Steam Deck and integrated GPUs at 60fps.
- **Effort**: large. Only worth it once the cheap wind field (items 2, 3 and 5) has shown the look works.

### Later

- **Ice**: reflections in the ice and snow that players sweep away are in (`Reflection::draw_ice`, `snow.rs`); frost sparkles with bloom, snowfall slowly refilling swept paths.
- **Transitions**: Crunda's `transition.fs` and `transition_move.fs`. Today's transitions are strong, so much later if at all.

## Where it's at (December 2026)

Done: 1 (river ripples, depth, wakes), 2 (river life: fish, striders, weeds; no glints or midges), 4 (heat
shimmer, via the road air), 5 (grass bushes and riverbed weeds), part of 7 (the fluid sim over roads). Also road
markings, reflections about where things stand, ice reflections, snow on the ice, and wear (off). First pass of 6 (gore). Not started:
3 (critters), the shared wind field. Performance: see `docs/progress.md` (Performance).

## Suggested order

1 → 2 → 3 delivers the river and the bushes, and builds the particle patterns and the wind field on the way. 4 is a quick, independent win to slot in anywhere. 5 and 6 are medium ports. 7 starts as a design doc once the wind field shows what a fluid sim would add.
