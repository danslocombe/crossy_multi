# River water

How the rivers are drawn: what it looks like, how it's built, what's tunable, what was tried and dropped, and
what's open. The plan it came from is `docs/visual-effects.md` (items 1 and 2); how to look at it is
`docs/scenes.md`. Values live in `windows/config` (live-reloaded); this doc names the settings, not their numbers.

## What it looks like

A river reads as water sunk below the ground with depth to it, rather than a blue checker stripe. From the top of a
river down:

- **The far bank's face**: an opaque band (`bank_wall_px`) at the top of the river, the ground dropping to the
  water. Everything about the water sits that much lower: its surface, the reflection, what's under it, the logs
  and anyone on them.
- **A shadow** from the far bank across the top of the water and over the logs there.
- **The reflection band**: the far bank (trees, grass, the bank face, players, cars on a road above), each thing
  reflected about where it stands, as real reflections work: what stands right on the bank reflects whole, things
  further back only the part that reaches past the waterline. It wobbles sideways and bends with the ripples.
- **Under the surface**: the river's checker, weed ribbons streaming with the current, fish shadows and the
  submerged part of each log (the "underlog"), all seen through the water: shifted sideways by the same wobble as
  the reflection (in step with it), bent by the ripples, and fading towards a deep blue away from the banks (so wide
  rivers have a deep middle).
- **On the surface**: darker patches drifting slowly with the river's current; ripples from players getting on and
  off logs, drowning, and log wakes, as faint light and dark pixels; water striders that skate and leave tiny
  ripples.
- **Logs and the raft** float at the water's level, below the bank face, and the near bank hides their bottom edge.
  Players on them sit at the same level.
- **The near bank's shallow edge**: a lighter row along the bottom of the river.

Still water is never perfectly still: the wobble always moves.

## How it's built

All of it is visual only: nothing feeds back into `core`, and every run of a scene is pixel-identical (randomness is
`FroggyRand` keyed off ticks, positions and rows).

### The water simulation (`windows/src/water.rs`, CPU)

- A height and a velocity per game pixel over the rows on screen: 160 wide, 24 rows of 8px from the row above the
  screen, anchored to world rows and shifted when the camera scrolls a row (new rows start flat).
- Each tick (`Water::tick`, from `Client::tick` after the players and logs), only on water rows (`River`,
  `LobbyRiver`; banks and screen edges are walls): pushes, then damped wave steps, with a weak pull back to flat
  (`restore`) so unbalanced pushes can't raise or lower the whole river.
- Pushes: getting on or off a log or the raft (found by comparing each player with last tick: land to water,
  water to land, or between river rows; moving along a log or around the raft doesn't splash), drowning, log
  wakes (a push ahead of each log group and a pull behind it from last tick's log positions, split between columns
  by sub-pixel position, plus a few random ripples behind), and river life (striders skating, fish rising).
- The patches' drift: each river (a run of water rows) drifts as one, at the average of its rows' log speeds times
  `patch_drift`, so rows with different speeds don't tear them apart.

### Drawing (GPU), in order

`Client::draw` with prepasses from `draw_game` in `main.rs`. `Water::wall_px` (the bank face) shifts things down:
the *waterline* is a river's top plus `wall_px`, and `Water::surface_blocks` gives each river from its waterline.

| Step | Where | What |
|---|---|---|
| Reflection prepass | `Client::draw_reflection_prepass` | What the water and ice reflect: sprites (and grass, the bank face), each upside down about where it stands. No ground, no logs (they're flat on the water), no ground decoration. |
| Underwater prepass | `Client::draw_underwater_prepass` | The river's checker, weeds and fish (`river_life.rs`) and underlogs, into the water's own target. |
| Ground | `draw_background` | The checker, trees, furniture; then wear (off by default) and the grass behind players. |
| Underwater pass | `water.fs` mode 0 | Over each whole river: the bank face (opaque rows), then the underwater target shifted down by `wall_px`, sideways by the wobble plus the slope, faded towards `depth_color` with depth, with the shallow edge. |
| Reflection band | `reflection.rs`, `mirror.fs` | From each waterline, the prepass as it is, shifted down by twice the bank face's height. |
| Surface pass | `water.fs` mode 1 | Patches, then crests, troughs and foam from the slope. |
| Striders | `river_life.rs` | On the surface. |
| Floating things | `Client::draw_floating` | Logs and the raft's logs `wall_px` lower, clipped to the river's surface; then the bank shadow over them. |
| Entities | `draw_entities` | Players (`PlayerLocal::water_drop` lowers them on the water), cars, particles, and the grass in front of players in depth order. A player on a river's bottom row is clipped at the river's bottom edge (`near_bank_clip`), so the near bank hides what of them reaches past it, as with the logs. |

### River life (`windows/src/river_life.rs`)

Weeds, fish and water striders are spawned per river row as it comes onto the grid (seeded from the map seed, round
and row, so a row always has the same ones). Fish wander under the surface, dart away from splashes and sometimes
rise with a small ripple; they keep to where they show after the bank shift (`Water::is_under_px`). Striders sit,
then skate with a ripple, and flee splashes; they keep below the bank face (`Water::is_surface_px`).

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

Everything is live-reloaded from `windows/config`.

- `[WaterConfig]` in `effects.ini`: the wave sim (`wave_speed`, `damping`, `steps_per_tick`, `restore`), pushes
  (`land_*`, `hop_*`, `drown_*`, `log_push`, `wake_*`), surface highlights (`crest_*`, `trough_*`, `foam_*`),
  distortion (`underwater_refraction`, `reflection_refraction`), depth (`depth_*`), banks (`bank_wall_*`,
  `bank_shadow_*`, `shallow_*`), underlogs (`underlog_*`), patches (`patch_*`).
- `[ReflectionConfig]` in `rendering.ini`: `mirror_ripple_px`, `mirror_ripple_freq` and `mirror_ripple_speed` are
  also the underwater wobble (shared on purpose so the two move together); `mirror_depth_px`, `mirror_strength`,
  `mirror_tint` for the band; `ice_strength`, `ice_tint` for reflections on ice.
- `[RiverLifeConfig]` in `effects.ini`: weeds (`weed_*`: clumps, ribbon length, depth, how flat they lie, the wave,
  splash push, colours, opacity), fish (`fish_*`), striders (`strider_*`).
- Console: `set water off` turns all of it off (`clear water` back); `set water_debug` shows raw heights (red up,
  blue down).

## Looking at it

Scenes (`windows/tests/scenes/`, see `docs/scenes.md`):

| Scene | Shows | Useful captures |
|---|---|---|
| `rivers` | Two log-filled rivers, nobody moving | `go+100`, `go+300` |
| `water` | A river straight above the start | `go+60` |
| `drown_splash` | A drowning (3 players so the round goes on) | `drown`, `drown+8`, `drown+30` |
| `log_hop` | Onto a log, then the next row's | `onto_log+12`, `next_log+12` |
| `log_over_grass` | On a bottom-row log above a grass patch | `on_log+10` |
| `raft_walk` | Onto the lobby raft, around it, off | `aboard+20`, `ashore` |
| `lobby` | The lobby river, nobody joined | `go+100` |

`python windows/tests/scenes/scenes.py run rivers --capture go+100,go+300 --tag before`, change something, `--tag
after`, `compare before after [--sheet]`. In the game: `goto rivers`, `goto log_hop next_log`.

## Tried and dropped

- **Darkness lighting** (shading the scene away from players): fought the bright board. Gone; bloom stayed.
- **Splash droplets**: pale specks that looked out of place.
- **Solid crest and trough colours**: far too strong; now low-opacity tints.
- **Per-row patch drift**: tore patches into seams between rows; now the whole river's average.
- **A second, deeper tier of patches**: tuned until it matched the first, so removed.
- **Reflecting the logs**: they're flat on the water; replaced by underlogs.
- **Mirrors under logs** (reflecting whoever stands on a log into the water below it, from a second prepass of only
  what's on the water): the row below is almost always another log or the bank, so they never showed in any
  scene; removed with their prepass.
- **Leaves** drifting on the surface: bright coloured pixels that looked out of place.
- **Alternative reflection looks** (dithered, stronger mirror, deeper wave): the default soft band shipped.
- **Mirroring the whole bank about one line** at the waterline (and then about a line a little above it): put the
  bases of trees further back in the middle of the river and cut players on the bank off at the knees; each thing
  is now reflected about where it stands.
- **Repainting the near bank over players** on a bottom-row log: painted over anything on the bank (grass, props,
  dust); the player is clipped instead.

## Open

- **Readability**: players on the water sit `bank_wall_px` lower than on land; needs feeling in play.
- **The near bank hides the bottom of bottom-row logs**. If that reads as cut-off logs rather than lower water,
  stop clipping.
- **The near-bank clip is only for players**: dust or bubbles at a bottom-row log can still show over the bank.
- **The bank shadow doesn't fall on players** (they draw after it).
- **Rivers whose rows flow opposite ways** have an average current near zero, so their patches barely drift.
- **The bank face is one colour** whatever is above it (grass, path, road).
- **Ice** isn't touched by any of this.
- **Captures from `scenes.py` are the 160px framebuffer**: bloom and the CRT need `--screen`.

## Next

- **Glints** on crests for bloom.
- Weeds: logs passing over don't touch them beyond their wake.
