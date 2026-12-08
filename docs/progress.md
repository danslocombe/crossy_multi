# Crunda port, tooling and visual effects: progress

`AGENTS.md` is the day-to-day reference; this is the record of what changed and why.

## Where the branches are (December 2026)

| Branch | State |
|---|---|
| `main` | Everything: the Crunda port and tooling, scenes, the visual effects (river, grass, wear, road markings and air, reflections, ice and snow), the performance work, bots, the ice fix, the palette and the off-screen bubbles. |
| `bots`, `ice-fix` | The map without a lock, the step refactor, bots (rows 21 to 25) and the ice generation fix. Merged into `main` (fast-forward); kept for history. |
| `multiplayer-replay-plan`, `multiplayer-replay-prototype` | The multiplayer investigation (below). `multiplayer-replay-plan` is in `main`; the prototype is separate. |
| `river-water`, `heat-haze`, `reflections`, `snow`, `perf` | Merged into `main`; kept for history. |

## Why

Road Toads and Crunda share a framework (raylib, the same style of client code), but Crunda had moved much
further: config hot reload, a better console, a CRT composite shader, a reflection prepass, agent tooling.
We reviewed both codebases and decided to **port, not share**: copy Crunda code into Road Toads, keep the
copies close to Crunda's files (differences marked `Road Toads:`) so later changes can be diffed across, but
never let a change in one game break the other.

## What was done, in order

| # | Change | Commits |
|---|---|---|
| 1 | `raylib-sys` from the same git source as Crunda (`danslocombe/raylib-rs`, `unstable`) instead of a local path. | `25da6c8` |
| 2 | Frame pacing (vsync on 59/60hz monitors, software 60fps cap otherwise) and resource dir lookup (next to the exe, up from `target/`, or the working dir; marked by `roadtoads.resource_info`). Shaders moved into `resources/shaders`. | `7780dbb` |
| + | Agent tooling: `AGENTS.md` (Crunda's code style plus Road Toads specifics), `CLAUDE.md`, the screenshot skill, `--seed`, `--screenshot*`, `--input-file`, `-c`, the `start_round` / `skip_title` console commands. Frame-counted music clock so captures repeat exactly. | `eb6c118`, `83911be` |
| 3 | Crunda's console (`console_lib.rs`): editing, history, Tab autocomplete, a log file, `help`. | `0a266d0` |
| 4 | Drawing no longer changes state: `draw(&self)` everywhere, animation in `IsEntity::tick_visuals`. Fixed bubbles and spectators animating while paused. | `ee770e9` |
| - | `windows` crate moved to Rust edition 2024 (Crunda's), so Crunda code copies across unchanged. | `2209b89` |
| 5 | Crunda's config system, complete: `config_manager.rs` (with the edit/flush API and tests), `file_watcher.rs`, `register_config!`, variants (`set`/`get`/`clear`). Client constants moved into `windows/config/*.ini`. `ConfigColor` (pink by default and on a bad value) and `FroggyGenArgs` ranges for spawning; the client moved to Crunda's git froggy-rand while `core` stays on crates.io 0.2.1 so maps and the simulation are unchanged. | `4b98610`, `c48d087`, `ac83fe0` |
| + | Functional tests: `--test file.rtt` plays per-controller input tracks through the real client in test mode and writes JSON (events, per-tick state, the map); Python `unittest` tests assert on it. `--record` turns real play into a test file. 15 tests, ~30s. | `89ac31d`..`2251b9c` |
| 6 | Crunda's composite CRT shader (`composite.fs`, `screen_shader.rs`) with every value in `rendering.ini`; RGB grille sized in screen pixels for the 160px framebuffer. Looks were variants (`classic`, `crunda`, `soft`); later collapsed to Dan's look as the only one (row 15). | `197141f`, `5c18adc` |
| 7 | Water reflections: Crunda's reflection prepass and `mirror.fs`. A band under the top edge of each river mirrors the far bank; the prepass draws sprites only over a transparent background so the water stays clean; the lobby raft draws on top. Look variants were later dropped (row 15) and the geometry reworked (row 17). | `4926aa2`, `20f4e99`, `ffebf5a`, `c0caf91` |

### Visual effects (`docs/visual-effects.md` is the plan, `docs/river-water.md` the river's detail)

| # | Change | Commits |
|---|---|---|
| 8 | Bloom (from Crunda; crowns glow), sprite outlines (the sail cutout), and a darkness lighting try that was removed. | `35ba246`..`ba3c36e` |
| 9 | Scenes: one `.rtt` format for functional tests, `goto` places and visual checks, with named marks, `scenes.py run/compare` captures, and `goto <scene> <mark>` / `play` in the game (`docs/scenes.md`). | `5b2e4e2`..`0a0ae1f`, `6388ba2` |
| 10 | River water (`water.rs`, `water.fs`): a CPU wave grid pushed by landings, hops, drownings and log wakes; an underwater layer with depth; drifting patches; the far bank's face with the water lower below it; logs, the raft and players on them at the water's level; underlogs; the near bank clipping players on a river's bottom row. River life (`river_life.rs`): fish, striders. | `ad6798d`..`c8e244d`, `09da2a0` |
| 11 | Grass from Crunda (`grass.rs`): rope stalks. Path rows grow bushes (fans of stalks) that sway in a breeze, part round players and get swept by cars; stalks rooted low in a row draw in front of players; two colours like the checker. The riverbed grows weed ribbons lying along the current with a travelling wave. | `8110000`..`55b871a` |
| 12 | Wear (`wear.rs`): worn paths along the tile edges players use; off by default (`set wear on`), not yet settled on. A per-tile footprint version came first and was dropped. | `8d8d484`, `e4bd51e` |
| 13 | Road markings: yellow edge lines inset from the edges, a dashed centre line where the traffic changes direction (`RoadMarkingsConfig`). | `ef6b8a7` |
| 14 | Road air (`road_air.rs`, `road_air.fs`, `heat_haze.fs`): a small CPU fluid sim per road. Cars are moving bodies with exhaust, players push the air, hot air rises; the fumes draw in solid bands under the cars and players, and the temperature bends the ground over the road (heat shimmer). Tried first: blending the last frame back over the road (greyed it), and a heat-only grid. | `adf8e08`..`b21bbd4` |
| 15 | Cleanup before merging: the CRT look collapsed to Dan's values, unshipped variants removed (reflection looks, halo, leaves, deep patches, the mirrors under logs that never showed). | `c3b74ec` |
| 16 | Each branch (`river-water`, `heat-haze`, `reflections`, `snow`, `perf`) fast-forwarded into `main` when done. | |
| 17 | Reflections about where things stand: the prepass draws each sprite upside down about its own base (a transform, so draw code doesn't know), fading out 12px below it, and the water samples it as it is, shifted by the bank's height. Trees further back no longer reflect into the middle of the river; players on the bank reflect whole. Reflections on ice. | `da117ce`, `84c2404` |
| 18 | Snow on the ice (`snow.rs`, `snow.fs`): drifted against the blocks and edges, thin in the open so ice shows; players sweep paths through it; drawn in one pass from a texture. | `7a4dacd`..`5f91e01` |

### Performance

| # | Change | Commits |
|---|---|---|
| 19 | Profiling from Crunda: `debug_events.rs` (`timed_block!`), the F1 overlay (`draw_analysis.rs`), `perf_dump`; `--perf-log <path>` for automated runs; `long_climb.rtt` (6000 ticks of climbing, with the dev-only `invincible` switch: nobody dies, nothing blocks). It showed frame time growing over a round: about 9ms to 37ms (debug) as cars, logs and props piled up. | `d7e25c2` |
| 20 | Pruning: cars and logs only for rows near the screen (core `get_cars_in_rows` / `get_lillipads_in_rows`), props pruned below the screen (the check mixed rows and pixels), water wakes compare logs a row at a time. `long_climb`'s last 1000 frames: 37ms to 11ms (debug); all scenes capture identically. | `bfeeb97`, `d9a1629` |

What's left per frame depends on what's on screen, not how far a round has gone: in a debug build the road air (up to
about 6ms with several roads), the reflection prepass (1 to 2.5ms; it flushes the batch per mirrored object) and the
water simulation (up to about 1.7ms). Release builds are several times faster; `opt-level = 1` for dev builds and
fewer pressure passes in the road air are the cheap next steps.

### Bots (branch `bots`; `docs/bots.md`, `docs/bots-status.md`)

| # | Change | Commits |
|---|---|---|
| 21 | The map without a lock: generated only by the `Timeline` between ticks (`generate_ahead`, 64 rows above the screen), read through `&Map` everywhere else; rows indexed by id with their own cars or logs; queries don't allocate; a read outside what's generated asserts. States, events and captures identical. | `0d1a9bd` |
| 22 | `PlayerState::step` with a `StepContext` instead of a whole `GameState`; `should_kill` public and silent; `ice_slide_input` shared. So a bot can step itself at future ticks with the simulation's rules. | `6f5b028` |
| 23 | Bots: weighted A* over a bot's own moves towards a distance field (solves ice), plans kept until stale, polite and giving way; `add_bot`. The map's read check caught a camera bug at round changes (`4df2cb0`). | `57f3101`, `4df2cb0` |
| 24 | Bots like people (gaps, hesitation, a margin round cars, mistakes), aggression (kills checked with the rules, hunting) and defence (a threat map); `bots.ini`. | `1b0855d`, `7992ccd` |
| 25 | Bot frame time: replanning only when it matters, one search a tick, a tick budget, core optimised in dev builds (debug client's `Bots` block 3.5ms to 0.1ms a frame). | `98a1b79` |
| 26 | Ice sections can always be crossed (7% couldn't): puzzles placed the way up they were checked, checked against the walls of the row below, the row above kept as open, no ice on ice. `ice_audit` report and `ice_sections_can_be_crossed` test. Changed every seed's ice. | `24ed0b5` (`ice-fix`) |
| 27 | Bot debug view (`set bot_debug`): each bot's plan and how its last search ended. Start on a gamepad pauses (without Steam Input). | `3bc888b`, `d0c5996` |
| 28 | Bots look like bots: an antenna, a bent `GrassStalk` on the head (one offset per skin) that wobbles as they move, drawn behind them, with a light on the end (green hopping, red standing) that glows through the bloom. | `19d8544`..`beb57be` |
| 29 | Config colours from a small palette, as in Crunda: the board's colours (`GRASS`, `PATH`, `RIVER`, `RIVER_DARK`, `ROAD`, `ICE`) and the characters' (`FROG`..`SAUSAGE`) join PICO-8's; every config hex is now a palette name or lerp (water shades of `RIVER_DARK`, small shifts); `scripts/find_color_lerps.py` ported. | `eb4a856`, `fe99307` |
| 30 | Bots fidget in the countdown. Bots with gaps stalled at river banks (36 rows a minute): plans now aim at the safe row past the next hazard, gaps can be hurried (`hurry_cost`) to catch a log, and the search no longer fills with near copies of nodes; 180 rows a minute with `bots.ini`'s values. | `432f974` |
| 31 | Players off the screen but alive (below it before the kill line, or off a side on a log) show in a bubble at the edge with an arrow to them. | `589771d` |

The earlier multiplayer investigation (`575ec68`, `docs/multiplayer*`) is in `main`. The replay-first prototype that
followed it (the `replay/` crate and the `replay` console command) is on the branch `multiplayer-replay-prototype`
(`ccae424`); it predates the console and `main.rs` changes.

## Where things are

| Area | Files |
|---|---|
| Launch flags | `windows/src/launch_args.rs` (all flags documented at the top) |
| Console | `windows/src/console.rs` (commands), `console_lib.rs` (Crunda's) |
| Config | `windows/src/config.rs`, `config_manager.rs`, `config_types.rs`, `file_watcher.rs`; values in `windows/config/{rendering,style,effects,entities,audio,ui,bots}.ini` |
| Palette | the colour constants in `windows/src/main.rs` (`NAMED_COLORS` in `config_types.rs`); `scripts/find_color_lerps.py` |
| Bots | `core/src/bot.rs` (and `bot/tests.rs`, `core/tests/bot_alloc.rs`); `windows/src/bot_config.rs`, `antenna.rs`, bots in `player_local.rs` (`PlayerInputController`); `bots.ini`; `docs/bots.md`, `docs/bots-status.md` |
| Map | `core/src/map/` (generation in `mod.rs`, ice in `icy.rs`, `ice_audit` in `tests.rs`) |
| Off-screen players | `windows/src/offscreen.rs`, `[OffscreenConfig]` in `ui.ini` |
| Scripted input and recording | `windows/src/scripted_input.rs`, `input.rs` (real devices gated / recorded) |
| Functional tests | `windows/src/functional_test.rs`; `windows/tests/functional/` (`rt.py`, `*.rtt`, `test_*.py`); spec in `docs/functional-tests-spec.md` |
| Frame | `draw_game` in `main.rs`: reflection prepass, `Client::draw` into the 160x160 framebuffer, screen shader to the window |
| Screen shader | `windows/src/screen_shader.rs`, `windows/resources/shaders/composite.fs` |
| Reflections | `windows/src/reflection.rs`, `windows/resources/shaders/mirror.fs`, `reflect_prepass.fs` |
| Scenes | `windows/src/scene.rs`, `windows/tests/scenes/*.rtt`, `scenes.py`; `docs/scenes.md` |
| River | `windows/src/water.rs`, `river_life.rs`; `water.fs`; `docs/river-water.md` |
| Grass and weeds | `windows/src/grass.rs`, `rope.rs` |
| Roads | road markings in `client.rs`; `windows/src/road_air.rs`; `road_air.fs`, `heat_haze.fs` |
| Ice | `windows/src/snow.rs`, `snow.fs`; reflections in `reflection.rs` |
| Wear | `windows/src/wear.rs` (off by default) |
| Profiling | `windows/src/debug_events.rs`, `draw_analysis.rs`, `perf_log.rs`, `ring_buffer.rs`; `long_climb.rtt` |

## How to use it

```
cargo build --manifest-path windows/Cargo.toml --no-default-features      # dev build, no Steam
python -m unittest discover -s windows/tests/functional -v                # functional tests
python windows/tests/functional/rt.py windows/tests/functional/car_death.rtt --map
windows/target/debug/roadtoads.exe --record tmp/game.rtt --seed rec1 --start lobby
windows/target/debug/roadtoads.exe --seed rt10 -c "start_round 2"
python windows/tests/scenes/scenes.py run rivers --capture go+100 --tag before      # then --tag after, compare
windows/target/debug/roadtoads.exe --test windows/tests/scenes/long_climb.rtt --ticks-per-frame 1 --state-every 1000 --perf-log tmp/perf/long.csv
```

In the game: F1 shows the per-block timings (dev builds); `goto <scene> [mark]`, `play <scene>`.

Console (backtick): `help`, `start_round [n]`, `skip_title`, `set <variant> [value]` / `clear <variant>` /
`get`, plus the older `lobby`, `new`, `win`, `min_players`, `skin`. Any `windows/config/*.ini` edit reloads live.

## Verification that came with it

- Every refactor that shouldn't change pixels was checked with deterministic title / lobby / round captures
  (pixel-identical before and after): drawing purity, config moves, the edition change, the shader port at its
  "classic" values, reflections when no water is on screen.
- The functional tests pass at 1 and 16 ticks per frame and run deterministically; a recorded 3-0 game replays
  exactly.

## Decisions worth remembering

- **Port, don't share.** Keep ported files close to Crunda's and mark differences `Road Toads:`.
- **Config is client-only.** Simulation values in `core` stay in code: live changes would break determinism.
- **`core` keeps froggy-rand 0.2.1.** The git version hashes differently; switching core would change every
  seed's map and break replays and tests.
- **Tests use fixed seeds.** They're deliberately coupled to map generation, so a generation change shows up as
  failures to check and re-record.
- **The map is generated only between ticks.** `Timeline` generates `GENERATE_AHEAD_ROWS` above the screen after each
  tick; everything else reads `&Map` without locks and stays within that (and never below y = 20).
- The Steam and no-Steam builds write the same exe; build `--no-default-features` before running tests.
- **Visual effects are client-only and tick-driven** (`FroggyRand` keyed off ticks, rows and positions; state
  stepped in `Client::tick`, drawing only reads), so scene captures are identical run to run and at any tick rate.
  The one effect that read the last drawn frame (the feedback heat haze) was dropped.
- **Grids anchored to world rows** (water, wear, snow, the road air per road) scroll with the camera and drop what
  leaves; cars and logs are only made for rows near the screen. Anything per round must stay bounded by the screen,
  not by how far the round has gone.
- **`invincible` is dev only.** It changes the round's rules, for scripted long runs.
