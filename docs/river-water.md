# River water: where it's at

Status, December 2026: on the `river-water` branch (not merged to `main`). This is the state of the river work
after a few days of iterating with Dan: what it looks like, how it's built, what's tunable, what was tried and
dropped, and what's open. The plan it came from is `docs/visual-effects.md` (items 1 and 2); how to look at it is
`docs/scenes.md`.

## What it looks like

A river now reads as water sunk below the ground with depth to it, rather than a blue checker stripe. From the top
of a river down:

- **The far bank's face**: a 2px opaque band (`bank_wall_px`) at the top of the river, the ground dropping to the
  water. Everything about the water sits that much lower: its surface, the reflection, what's under it, the logs
  and anyone on them.
- **A shadow** from the far bank across the top of the water and over the logs there.
- **The reflection band**: the far bank (trees, the bank face, cars on a road above) mirrored about a line just
  above the waterline, so only the upper part of what's on the bank shows. It wobbles sideways and bends with the
  ripples.
- **Under the surface**: the river's checker, weeds on the riverbed, fish shadows and the submerged part of each
  log (the "underlog"),
  all seen through the water: shifted sideways by the same wobble as the reflection (in step with it), bent by the
  ripples, and fading towards a deep blue away from the banks (so wide rivers have a deep middle).
- **On the surface**: darker patches drifting slowly with the river's current; ripples from players getting on and
  off logs, drowning, and log wakes, as faint light and dark pixels; water striders that skate and leave tiny
  ripples.
- **Logs and the raft** float at the water's level, below the bank face, and the near bank hides their bottom edge.
  Players on them sit at the same level. Players and particles on the water are reflected in the water under the
  log they stand on (though usually another log covers it, see Open).
- **The near bank's shallow edge**: one lighter row along the bottom of the river.

Still water is never perfectly still now: the wobble always moves.

## How it's built

All of it is visual only: nothing feeds back into `core`, and every run of a scene is pixel-identical (randomness is
`FroggyRand` keyed off ticks, positions and rows).

### The water simulation (`windows/src/water.rs`, CPU)

- A height and a velocity per game pixel over the rows on screen: 160 wide, 24 rows of 8px from the row above the
  screen, anchored to world rows and shifted when the camera scrolls a row (new rows start flat).
- Each tick (`Water::tick`, from `Client::tick` after the players and logs), only on water rows (`River`,
  `LobbyRiver`; banks and screen edges are walls): pushes, then two damped wave steps, with a weak pull back to
  flat (`restore`) so unbalanced pushes can't raise or lower the whole river.
- Pushes: getting on or off a log or the raft (found by comparing each player with last tick: land to water,
  water to land, or between river rows; moving along a log or around the raft doesn't splash), drowning, log
  wakes (a push ahead of each log group and a pull behind it from last tick's log positions, split between columns
  by sub-pixel position, plus a few random ripples behind), and river life (striders skating, fish rising).
- The patches' drift: each river (a run of water rows) drifts as one, at the average of its rows' log speeds times
  `patch_drift`, so rows with different speeds don't tear them apart.
- About 0.15ms a tick in the debug build.

### Drawing (GPU), in order

`Client::draw` with prepasses from `draw_game` in `main.rs`. `Water::wall_px` (the bank face) shifts things down:
the *waterline* is a river's top plus `wall_px`, and `Water::surface_blocks` gives each river from its waterline.

| Step | Where | What |
|---|---|---|
| Reflection prepass | `Client::draw_reflection_prepass` | What the bank band mirrors: sprites on the far bank, the bank face. No ground, no logs (they're flat on the water). |
| Floating prepass | `Client::draw_on_the_water` | Only what's on the water (players on logs or the raft, dust, bubbles, crowns over it), for the mirrors under logs. |
| Underwater prepass | `Client::draw_underwater_prepass` | The river's checker, weeds and fish (`river_life.rs`) and underlogs, into the water's own target. |
| Ground | `draw_background` | The checker, trees, furniture. |
| Underwater pass | `water.fs` mode 0 | Over each whole river: the bank face (opaque rows), then the underwater target shifted down by `wall_px`, sideways by the wobble plus the slope, faded towards `depth_color` with depth, with the shallow edge. |
| Reflection bands | `reflection.rs`, `mirror.fs` | The bank band from each waterline, and a band under each log's front edge from the floating prepass. Each mirrors about a line `mirror_inset_px` above its edge. |
| Surface pass | `water.fs` mode 1 | Patches, then crests, troughs and foam from the slope. |
| Striders | `river_life.rs` | On the surface. |
| Floating things | `Client::draw_floating` | Logs and the raft's logs `wall_px` lower, clipped to the river's surface; then the bank shadow over them. |
| Entities | `draw_entities` | Players (`PlayerLocal::water_drop` lowers them on the water), cars, particles. A player on a river's bottom row is clipped at the river's bottom edge (`near_bank_clip`), so the near bank hides what of them reaches past it, as with the logs. |

Bloom is on (only crowns glow).

### River life (`windows/src/river_life.rs`)

Weeds, fish and water striders are spawned per river row as it comes onto the grid (seeded from the map seed, round and
row, so a row always has the same ones). Fish wander under the surface, dart away from splashes and sometimes rise
with a small ripple; they keep to where they show after the bank shift (`Water::is_under_px`). Striders sit, then
skate with a ripple, and flee splashes; they keep below the bank face (`Water::is_surface_px`). Leaves drift with
the current but are off (`leaf_chance = 0`).

Weeds are long ribbons of rope stalks rooted on the riverbed (`grass.rs`, a port of Crunda's grass stalks; each river
row has its own `RopeWorld`, dropped with the row), so they read differently from the land grass (short bushes) and
its reflection. They lie along the current: the rest direction is mostly downstream, the way the row's logs go (from
the map's `inverted`, not the measured current, which is zero on a round's first tick; the lobby river picks a way
per row). Each tick a ribbon is pushed along its rest direction (Crunda's `up_force`, here nearly as strong at the
tip, as the current's drag), pushed downhill by the water's slope (`Water::slope_at`, so ripples and log wakes move
them), waved by a sideways push whose phase travels from root to tip, and shoved away from splashes;
`RopeNode::damp` adds water drag on top of `RopeConfig`'s friction. Roots keep `weed_min_depth_px` below the river's
top, clear of the reflection band. Drawn as pixel lines, base to tip colour, at `weed_opacity`, into the underwater
layer, so they wobble and fade with depth like the fish.

## Tuning

Everything is live-reloaded from `windows/config`. Current values are Dan's.

`[WaterConfig]` in `effects.ini`:

| Area | Settings |
|---|---|
| Wave sim | `wave_speed` 0.3, `damping` 0.96, `steps_per_tick` 2, `restore` 0.004 |
| Pushes | `land_impulse` -1.2 / `land_radius` 4, `hop_impulse` -0.5 / 3, `drown_impulse` -1.8 / 5, `log_push` 0.25, `wake_chance` 0.004, `wake_spread` 6, `wake_impulse` -0.3 |
| Surface highlights | `crest_threshold` / `trough_threshold` 0.08, `foam_threshold` 1.2; colours and opacities (crest white 0.18, trough `2a2a80` 0.15, foam white 0.5) |
| Distortion | `underwater_refraction` 8, `reflection_refraction` 8 (pixels per unit of slope) |
| Depth | `depth_color` `3434a8`, `depth_fade` 0.25, `depth_px` 14, `depth_steps` 4 |
| Banks | `bank_wall_px` 2, `bank_wall_color` `lerp(beige, blue, 0.8)`, `bank_shadow_*` (`1e1e5a`, 2px, 0.65), `shallow_*` (`b4b4f4`, 1px, 0.25) |
| Underlogs | `underlog_tint` `4a4a8c`, `underlog_opacity` 0.85, `underlog_px` 2 |
| Patches | `patch_scale` 14, `patch_threshold` 0.6, `patch_deep_threshold` 0.75, `patch_drift` 0.2, `patch_ripple` 12, `patch_morph` 0.05, `patch_color` `2a2a80`, `patch_opacity` / `patch_deep_opacity` 0.1 |
| Debug | `set water_debug` shows raw heights (red up, blue down) |

`[ReflectionConfig]` in `rendering.ini`: `mirror_ripple_px` 0.6, `mirror_ripple_freq` 0.4, `mirror_ripple_speed`
0.08 are also the underwater wobble (shared on purpose so the two move together); `mirror_inset_px` 2 is how far
above the water's edge the mirror line sits; `mirror_depth_px`, `mirror_strength`, `mirror_tint` for the bands.

`[RiverLifeConfig]` in `effects.ini`: weeds (clumps, ribbon length, `weed_min_depth_px`, `weed_lie` for how flat
they lie along the current, `weed_stand`, `weed_drag`, `weed_water_push`, the wave `weed_wave_*`, splash push,
colours, `weed_opacity`), fish (`fish_chance` 0.8, up to 2 per row, speeds, flee, rising, colour
`2a2a80` at 0.35), striders (`strider_chance` 0.6, skating, colour `1a1a40` at 0.45), leaves (`leaf_chance` 0).

## Looking at it

Scenes (`windows/tests/scenes/`, see `docs/scenes.md`):

| Scene | Shows | Useful captures |
|---|---|---|
| `rivers` | Two log-filled rivers, nobody moving | `go+100`, `go+300` |
| `water` | A river straight above the start | `go+60` |
| `drown_splash` | A drowning (3 players so the round goes on) | `drown`, `drown+8`, `drown+30` |
| `log_hop` | Onto a log, then the next row's | `onto_log+12`, `next_log+12` |
| `raft_walk` | Onto the lobby raft, around it, off | `aboard+20`, `ashore` |
| `lobby` | The lobby river, nobody joined | `go+100` |

`python windows/tests/scenes/scenes.py run rivers --capture go+100,go+300 --tag before`, change something, `--tag
after`, `compare before after [--sheet]`. In the game: `goto rivers`, `goto log_hop next_log`.

## Tried and dropped

- **Darkness lighting** (shading the scene away from players): fought the bright board. Gone; bloom stayed.
- **Splash droplets**: pale specks that looked out of place.
- **Solid crest and trough colours**: far too strong; now low-opacity tints.
- **Per-row patch drift**: tore patches into seams between rows; now the whole river's average.
- **Reflecting the logs**: they're flat on the water; replaced by underlogs.
- **Mirrors under logs sampling the main prepass**: picked up the bank (the "confusing shapes"); they have their own
  prepass now.
- **Leaves**: bright coloured pixels; off for now (`leaf_chance = 0`).

## Open

- **Player reflections on logs rarely show**: the row below a player is almost always another log (or the bank),
  which draws over the reflection. Sparser logs would show them; drawing reflections over the logs below would be
  wrong physically.
- **Readability**: players on the water sit `bank_wall_px` (2px) lower than on land. Fine in captures; needs feeling
  in play.
- **The near bank hides the bottom 2px of bottom-row logs**. If that reads as cut-off logs rather than lower water,
  stop clipping.
- **The near-bank clip is only for players**: dust or bubbles at a bottom-row log can still show over the bank.
- **The bank shadow doesn't fall on players** (they draw after it).
- **Rivers whose rows flow opposite ways** have an average current near zero, so their patches barely drift.
- **The bank face is one colour** whatever is above it (grass, path, road).
- **Ice** isn't touched by any of this.
- **Captures from `scenes.py` are the 160px framebuffer**: bloom and the CRT need `--screen`.

## Next

- **Riverbed weeds**: in (see River life), first pass. Open: colours and density need Dan's eye; logs passing over
  don't touch them beyond their wake; the same `grass.rs` stalks could go on land next (`docs/visual-effects.md`
  item 5).
- **Glints** on crests for bloom.
- **Merging**: the branch carries the scenes system too (also on its own `scenes` branch as a single commit). Either
  squash the river work into a few commits (water, river life, depth) and merge, or land scenes first.
