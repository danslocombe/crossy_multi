# Road Toads

A couch multiplayer arcade game: up to a handful of toads (and birds, ducks, snakes...) race up an endless crossy-road style map of roads, rivers and ice; last one alive wins the round, first to three round wins takes the game. Rust, rendering and audio through raylib. Shares its framework lineage with Crunda (`D:/crunda_web`), but the codebases are deliberately separate: port code across, don't share it.

This file is the shared guidance for every coding agent. `CLAUDE.md` only imports it.

## Project Structure

- `/core` (`crossy_multi_core`) — the deterministic game simulation: `GameState`, `Sim` (a state and its map, stepped a tick at a time), the rules state machine (`crossy_ruleset.rs`), map generation (`map/`), players. No raylib.
- `/windows` (`roadtoads`) — the native game client: raylib rendering, audio, input, menus, console. The shipping game.
- `/web-client`, `/web-server` — the older browser multiplayer client (wasm) and its server. Don't build (core has moved on); kept for reference. See `docs/multiplayer-reassessment/` for the multiplayer investigation.
- `/rollback` (`crossy_rollback`) — online play: rollback over `core`: `Timeline` (the last few frames' states and inputs, to correct a frame's inputs and replay; the client's local game uses it too) and `Session` (one peer of an online game: predicts the others' inputs, replays when they arrive; machines join and leave through the coordinator, peer 0; messages in a compact binary encoding). No IO, no raylib. `cargo test --manifest-path rollback/Cargo.toml`. See `docs/rollback.md`.
- `/rollback_harness` — plays rollback sessions against each other over a fake network (delay, jitter, loss, outages, cut links, drift, frozen peers, machines joining and leaving; bots or random players) and checks every confirmed frame against a reference run. `run`/`soak` commands; failures write a repro scenario to `tmp/rollback/`. `cargo test --manifest-path rollback_harness/Cargo.toml`. See `docs/rollback.md`.
- `/map_benchmark` — map generation benchmark.
- `/docs` — design notes and plans (`docs/multiplayer-reassessment`, `docs/scenes.md`).
- `/sprs` — Aseprite sources. Exported PNGs live in `windows/resources/sprites/`.
- `/storepage`, `/gifs` — marketing material.
- `/scripts` — tools: `find_color_lerps.py` (config colours as palette lerps, see Config System).
- `/tmp` — scratch output (screenshots etc.), ignored by git.

There is no Cargo workspace: each crate has its own manifest and `Cargo.lock`.

## Building and Running

Run cargo from `windows/` (or pass `--manifest-path windows/Cargo.toml`).

- `cargo g` (from the repo root, aliases in `.cargo/config.toml`) — build and run the dev build without Steam; game arguments after `--` (`cargo g -- --net 0`). `cargo gr` is the release build, `cargo gs` the default features (demo, Steam).
- `cargo build --no-default-features` — dev build without Steam (no `steam_api64.dll` needed). Prefer this for agent work.
- `cargo build` — default features are `demo` and `steam`; running needs `windows/dependencies/steam_api64.dll` next to the exe or on `PATH`.
- `prepare_build.bat` — release build with `publish,demo,steam` into `windows/builds/`.
- Dev builds compile `core` optimised (`[profile.dev.package.crossy_multi_core] opt-level = 3` in `windows/Cargo.toml`): bot searches are ~7x slower without, and it costs nothing in build time. For stepping through core in a debugger, set it to 0 for a while.

Resources (sprites, sounds, fonts, shaders) live in `windows/resources/`, found at startup by `resource_dir.rs`: next to the exe, then up from `target/<profile>/`, then relative to the working directory. A resource dir is marked by `roadtoads.resource_info`. Shaders are in `windows/resources/shaders/`.

raylib comes from `raylib-sys` on the `unstable` branch of `github.com/danslocombe/raylib-rs`, the same source as Crunda. For local raylib work, swap to the commented path dependency in `windows/Cargo.toml`.

The game ticks once per frame and must run at 60fps; `update_frame_pacing` in `main.rs` uses vsync on 60hz monitors and a software cap otherwise.

## Dev Launch Arguments and Console

Arguments (parsed in `windows/src/launch_args.rs`; everything but `--debug` is ignored in publish builds):

- `--debug` — show console log lines on screen.
- `--seed <seed>` — fixed map seed (otherwise random per launch).
- `--screenshot <ticks>`, `--screenshot-interval <n>`, `--screenshot-dir <dir>`, `--screenshot-framebuffer` — live capture of the window then exit. See `.github/skills/screenshot/SKILL.md`.
- `--test <file.rtt> [--json <out>] [--ticks-per-frame <n>] [--state-every <n>]` — play a scene in test mode, see Functional Tests and Scenes.
- `--capture <mark>[+N],...` (or `all`), `--screen`, `--region x,y,w,h` — with `--test`, save captures at marks: the 160x160 framebuffer (pixel), or after the screen shader at 1000x800 (`--screen`), cropped to a framebuffer region.
- `--record <file.rtt> --seed <seed> [--start title|lobby|round] [--controllers <n>]` — play normally and save every press as a test input file on exit.
- `--ticks-per-frame <n>` — simulation ticks per window update (default 1; 16 for `--test`).
- `--net <peer> [--net-peers a:port,b:port,..] [--net-device arrows|wasd|pad0..3] [--net-bot] [--net-delay-ms n] [--net-jitter-ms n] [--net-loss 0..1] [--net-predicted-outcomes] [--net-raw-hops] [--net-input-delay n]` — a networked game over UDP (`windows/src/net_game.rs`, a `crossy_rollback::Session`): one window per peer, peer 0 the coordinator, one player each, straight into a round; `--seed` must match (default `net`); the fake delay, jitter and loss act on both directions of the window they're set in (so one window sets the link), and can be changed live with the `net_lag` console command (`net` lists the others: `net_outage`, `net_bot`, `net_outcomes`, `net_hops`; F3 steps through lag presets). Default peers are `127.0.0.1:7000,127.0.0.1:7001`, so `--net 0` and `--net 1` in two windows is a local game. Status lines (`net: ...`) go to the console and the terminal, and a short one to the top of the window (F2). `scripts\net_local.bat` opens both windows. `--net-loopback` (`scripts\net_bot.bat`) is one window against bots in the same process (`windows/src/net_loopback.rs`: their own sessions, linked by queues through the same fake lag instead of UDP); a scene that starts `net` plays that way in test mode. See `docs/rollback.md`.
- `-c <command> <command> ...` — console commands run before the first tick, one per argument. Must be last.

Ticks are `Client::tick`s (60 a second), numbered from 1 after setup; with one tick per frame they're the same as frames.

The in-game console opens with backtick. It's ported from Crunda's `client_lib/console_lib.rs` into `windows/src/console_lib.rs`; keep that file close to Crunda's so later changes port across. It has cursor editing, history (Up/Down, saved to `console.history`), Tab argument autocomplete (`AutocompleteHandler`), and appends everything it prints to `log.txt`; both live in the settings storage folder (`%APPDATA%/crossy`, `~/.crossy` on Linux). Commands are registered in `init_console` in `windows/src/console.rs` as `fn do_x(args: &[&str], client: &mut Client)`; `help` lists them. Useful ones:

- `goto` / `goto <scene> [<mark>[+N]]` — list the scenes / restart on a scene; with a mark, replay its inputs as fast as possible to that moment, then you have control. `play <scene>` plays its inputs at real speed then hands over; `stop` ends that early. See Scenes.
- `invincible [on|off]` — nobody dies and nothing blocks (dev only, for scripted long runs).
- `perf_dump [path]` — the debug events' timings as CSV (F1 shows them on screen).
- `start_round [players]` — leave the title screen, join players bound to arrows, wasd, pad0.. and run the simulation (lobby bypassed, no inputs) until the round starts. Lowers `min_players` if fewer players are requested.
- `add_bot [count]` — join players driven by bots (see Bots); they stand still in the lobby, so follow with `start_round`.
- `skip_title`, `lobby [seed]`, `restart`, `new [seed]`, `win [player]`, `min_players <n>`, `add_player`, `skin [player] <skin>`, `debug`, `trailer_mode`.
- `start_recording <name>` / `stop_recording` — dump framebuffer PNG frames to `gifs/<name>/`.
- `glitch <tear 0..1> [palette_scramble count]` — trigger the glitch pass.
- `get` / `set <key> [value]` / `clear <key>` — config variants (see Config System). `panic [message]` crashes on purpose.

## Profiling

Crunda's debug events are ported (`windows/src/debug_events.rs`, `ring_buffer.rs`, `draw_analysis.rs`; keep them close to Crunda's). Wrap a scope in `let _b = crate::timed_block!("Name");` and it shows as its own line in the **F1** overlay (dev builds: per-block time over the last frames, mean, max, p99, and the 16.7ms line; PageUp/PageDown pick, Insert toggles, Home toggles all). The frame, `Client::tick`'s systems and `draw_game`'s prepasses are already timed. `perf_dump [path]` writes the timings as CSV. For automated runs, `--perf-log <path>` writes each block's mean and entity counts every 60 frames; run a scene at one tick per frame so every tick is drawn, e.g. `roadtoads --test windows/tests/scenes/long_climb.rtt --ticks-per-frame 1 --state-every 1000 --perf-log tmp/perf/long.csv`. `long_climb` climbs for 6000 ticks with `invincible` on (a dev console command and `GameConfig` flag: nobody dies and nothing blocks), so it shows costs that grow over a long round. Debug builds are unoptimised, so absolute numbers are several times a release build's; compare runs of the same build.

## Functional Tests

Spec: `docs/functional-tests-spec.md`. The game plays a `.rtt` input file through the real client and writes what happened as JSON; Python tests (standard library `unittest`) assert on it.

```
cargo build --manifest-path windows/Cargo.toml --no-default-features
python -m unittest discover -s windows/tests/functional -v
python windows/tests/functional/rt.py car_death --map   # print what happens
```

- **Input files** (scenes, `windows/tests/scenes/*.rtt`, found by name): `seed`, `ticks`, `controllers`, `start title|lobby|round|net`, optional `command` and `capture <tick>` lines, then a track per controller, e.g. `p1 9w8w8w`. A track is `<buttons><wait>` tokens from tick 1: `w a s d` (up, left, down, right) and `x` (action) pressed on the current tick, then `<wait>` idle ticks; a bare number is a wait. `pN` is the Nth device in join order (arrows, wasd, pad0..pad3). Parsing is in `windows/src/functional_test.rs` (`parse_track`, with unit tests).
- **Test mode** (`--test`): only the file's presses reach the game (no real keyboard or pads), default settings, no user files written, muted, hidden window, no frame cap, 16 ticks per frame. Runs are deterministic and identical at any ticks per frame (drawing doesn't change state); `test_harness.py` checks the second on short scenes, and plays `long_run` once as a no-crash check.
- **JSON**: `events` (state, join, leave, hop, push, death with cause road/river/screen/log/other and `moving_to`, round_won, game_won, skin, title_left), `states` (the state after every tick, players keyed by controller), `map` (row types seen on screen per round, 0 is the lobby), `panic` (set if the game panicked; the JSON is still written). Exit code 0, 2 for a bad input file, 101 for a panic.
- **Python** (`rt.py`): `rt.run(file)` returns a `Run` with `events(type, **fields)`, `first`, `last`, `state_at(tick)`, `player_at(tick, controller)`, `rows(round)`; `rt.assert_same(file)` and `rt.assert_deterministic(file)`. Outputs go to `tmp/functional/<name>/`.
- **Writing a test**: pick a seed whose layout fits (a 1-tick `start round` run's `rows(1)` shows the first screen), write rough tracks, run `rt.py` to see the events, adjust, then freeze the file and assert. Seeds are fixed on purpose: tests are coupled to map generation, so a generation change shows up as failures to check and re-record.
- **Recording** (`--record`): for anything that needs skilled play. Recording runs one tick per frame with the deterministic clock and writes the presses the game read from real devices, so playing the file back reproduces the game. A recording of a bug is its repro.

## Scenes

Spec and intent: `docs/scenes.md`. A scene is a `.rtt` file in `windows/tests/scenes/`: seed, start, controllers, input tracks, and **marks** (`mark drown on death p1`, `mark go 1`): named moments. Functional tests, `goto` places (`water`, `rivers`, `road`, `ice`, `lobby`) and visual checks are all scenes.

- **Look at a moment**: `python windows/tests/scenes/scenes.py run <scene> --capture drown,drown+8 [--screen] [--region x,y,w,h] [--sheet]` saves captures to `tmp/scenes/<tag>/<scene>/` and prints when each mark landed. Pixel captures (160x160) are cheap; use `--screen` only for shader and bloom work.
- **Check a change**: `run ... --tag before`, change, `run ... --tag after`, `compare before after` prints changed pixel counts and boxes per capture; `--sheet` makes an image of only what changed. Read the text first and open images only when it surprises you.
- **In the game**: `goto <scene> <mark>` to jump to a moment and play from there; `play <scene>` to watch it.
- Add a scene for any case worth seeing again; prefer event marks over tick marks. Place scenes are checked by `windows/src/scene/tests.rs`.

## Architecture

- **Simulation (`core`)**: `Sim` is a `GameState` and the `Map` it reads; `Sim::tick(PlayerInputs)` simulates one tick (`TICKS_PER_SECOND`, 60). Time in the simulation is ticks only: `GameState::frame_id` is the clock (cars and logs are placed from it), and every duration (hops, pushes, countdowns) is a tick count. `GameState::rules_state.fst` (`CrossyRulesetFST`) is the game flow: `Lobby` → `RoundWarmup` (countdown) → `Round` → `RoundCooldown` → ... → `EndWinner` / `EndAllLeft`. `GameConfig` (`minimum_players`, `required_win_count`, `bypass_lobby`) lives on the rules state. The map (`core/src/map`) is generated from the seed per round, and only by `Sim`, which owns it: after each tick, `Map::generate_ahead` generates up to `GENERATE_AHEAD_ROWS` (64) rows above the top of the screen. Everything else (the simulation, the client) reads it through `&Map`, with no locks, and must stay within that far above the screen (the client clamps its camera to `CAMERA_MAX_ROWS_ABOVE_SCREEN`); a read of a row that isn't generated, or below the bottom of the level (y 20), asserts in debug builds and logs once and gets a plain path row in release. Rows are stored by row id, each with its road's cars or river's logs, so a car or log query only looks at its own row.
- **Client (`windows`)**: `Client::tick` reads input (`PlayerInputController` binds each local device to a `PlayerId`), ticks its `Timeline` (from `rollback`, keeping one frame: the local game doesn't roll back), then updates local visual entities (`EntityManager`: `PlayerLocal`s, cars, logs, props, dust, bubbles, crowns...) from the simulation state. `Client::draw` draws into a 160x160 render texture; `main.rs` draws that to the window through the screen shader (`resources/shaders/pause.fs`: CRT jitter, curvature, vignette). Tunable values are in config, see Config System.
- **Bots** (`core/src/bot.rs`, design and status in `docs/bots.md`): a player driven by a search (weighted A* over its own moves at future ticks, stepping its `PlayerState` with the simulation's own `step` and `should_kill`, other players frozen) towards a distance field to the top of the screen, following the plan until another player or the screen makes it stale. Deterministic and allocation free; `PlayerInputController` runs them as another input source.
- **Input** comes only from `windows/src/input.rs` (keyboard, raylib gamepads, Steam Input when enabled). Scripted input is injected there.

## Determinism

Everything in `core` simulation must be deterministic: the same seed and inputs must give the same states, which any replay or networking work relies on.

- Use `FroggyRand` (input hashing), seeded from simulation state; never `rand`, `std::time` or system entropy inside the simulation.
- Client-side visual randomness should also come from `FroggyRand` keyed off ticks/positions, so scene captures are repeatable frame for frame.
- `core` uses froggy-rand 0.2.1 from crates.io (`gen_unit` returns `f64`); the client uses the git version Crunda uses (`f32` `gen_unit`, `FroggyGenArgs`, a different hasher). They are separate crates to Cargo and no `FroggyRand` crosses between them. Don't move `core` to the git version: its output differs, which would change every seed's map and break replays.
- Check that scene captures (`scenes.py run ... --tag before` / `--tag after`, then `compare`) are identical before and after a change that shouldn't affect what's drawn.

## Rendering Principles

**Drawing doesn't change state.** `Client::draw` and every `IsEntity::draw` take `&self` and change nothing: no timers, animation steps, particle spawns or camera writes, so a frame can be drawn more than once (e.g. a reflection prepass). Visual-only animation goes in `IsEntity::tick_visuals`, which `Client::tick` runs once per tick after the simulation and pruning (also on the title screen), and never while paused. Values derived purely from existing state (e.g. a car's animation frame from its position) can be computed in `draw`.

**Frame structure** (`draw_game` in `main.rs`): the reflection prepass, the bloom prepass, the underwater prepass (`Client::draw_underwater_prepass`), the road air's ground prepass (`Client::draw_heat_prepass`), then `Client::draw` into the 160x160 framebuffer, then (only while active) the glitch pass on it in place, then the screen shader (`screen_shader.rs`, `resources/shaders/composite.fs`, ported from Crunda) to the window. In `Client::draw`: the ground (`draw_ground`: checker and furniture, road markings, wear, the grass behind players), the heat shimmer over roads, the water's passes, the logs, the road fumes, then the entities in depth order (with the grass in front of players), then overlays.

**Glitch** (`GlitchShader` in `windows/src/screen_shader.rs`, `resources/shaders/glitch.fs`, ported from Crunda): PICO-8 style torn bands (`VisualEffects::tear`: bands shift sideways and wrap, rows smear a colour from the same row or copy a nearby row; nothing goes black) and a palette scramble (`VisualEffects::palette_scramble`). Nothing in the game sets them by default (the white flash played better): `glitch <tear> [count]` to try them, `set glitch_shake` to tear on `screenshake()`, `set glitch_whiteout` to scramble instead of `whiteout()`'s white flash. The scramble rolls random `NAMED_COLORS` entries to greys each tick, and each pixel takes its nearest entry's remap. Copies are unblended (the framebuffer has partly transparent pixels), so the pass changes nothing when idle. Off with the flashing setting; tuning in `[ScreenShaderConfig]` (`rendering.ini`) and `[VisualEffectsConfig]` (`effects.ini`); `glitch <tear> [count]` to try it, `set no_glitch` to turn it off.

**Reflections** (`windows/src/reflection.rs`, ported from Crunda's reflection prepass; `resources/shaders/mirror.fs` is Crunda's, with `Road Toads:` changes). When a river (`River` or `LobbyRiver` rows) or ice is on screen, `Client::draw_reflection_prepass` draws what they reflect (sprites only: row furniture with extra rows above, grass, the bank face, actors, entities and particles; no ground, overlays, logs or ground decoration) onto a transparent target `margin` pixels bigger than the screen on every side, with the camera offset moved by the margin, **each thing upside down about its own base**, where it meets the ground, fading out to nothing `falloff_px` below it (`reflect_prepass.fs`; the prepass blends with a separate alpha so its colour is premultiplied, which `mirror.fs` undoes) (`reflection::begin_mirror`/`end_mirror`, a transform round its draw, so draw code doesn't know; bases from `Client::reflection_base`, rows about their bottom). That's the real geometry in this view: something d pixels back from the water and h tall reflects only the h - d that reaches past the waterline, so things further back don't put their bases in the middle of the river, and a player on the bank reflects whole. In the main pass, `Reflection::draw_water` draws a band under the top edge of each river sampling the prepass as it is (mirror.fs `premirrored`), shifted down by twice the bank face's height (the land stands that far above the water), and `draw_ice` does the same over every ice tile unshifted, faint and tinted. Logs, the raft (`draw_floating`) and players draw on top. Tuning is `ReflectionConfig` in `rendering.ini`. Never ask the map for rows below the bottom of the level (y 20).

**Bloom** (`windows/src/bloom.rs`, ported from Crunda; `BloomConfig` in `rendering.ini`, on by default, `set bloom off` to compare). `Client::draw_bloom_prepass` draws glowing things into the light target (`scale` times the framebuffer, camera zoomed to match); it's blurred with Crunda's `bloom_lightblur.fs` through a second target and `composite.fs` adds it (`lightTexture`, `bloomBlend`), so it shows only in screen captures (`frame_*.png`). Emitters are `draw_glow` methods on entities (crowns so far), called from the prepass; meant for particles and pickups.

**River water** (state and open questions: `docs/river-water.md`; `windows/src/water.rs`, `resources/shaders/water.fs`, `WaterConfig` in `effects.ini`). A height grid, one cell per game pixel over 24 rows from the row above the screen, anchored to world rows and shifted as the camera scrolls; a damped wave step runs on water rows only (banks and screen edges are walls) in `Client::tick`. Getting on or off a log or the raft and drowning push it (found by comparing players with last tick), and log groups push at their leading and trailing edges (speed from last tick's `get_lillipads`, the lobby raft from `raft_pos`) with random ripples in their wake. Drawing: `Client::draw_underwater_prepass` draws what's below the surface (the river's checker, weeds, fish, underlogs) into the water's underwater target; the underwater pass draws it into the river shifted sideways by the reflection band's ripple (same `ReflectionConfig` settings and phase) plus the water's slope, faded towards `depth_color` with distance from the banks, with the far bank's shadow and the near bank's shallow edge. The far bank has an opaque face (`bank_wall_px` rows) at the top of each river; the water sits that much lower: the underwater layer draws `bank_wall_px` down, and the reflection band and surface pass get `Water::surface_blocks` (each river below the face). Fish keep to `is_under_px`, striders to `is_surface_px`. What floats sits at the water's level too: `Client::draw_floating` draws logs and the lobby raft `wall_px` lower, clipped (scissor) to each river's surface so the near bank hides their bottom, in both the main pass and the reflection prepass (so nothing floating is mirrored as if on the bank); the raft's sail moves with it, and players on the water get `PlayerLocal::water_drop` (set in `Client::tick`, blended across a hop on or off). Logs are flat on the water, so they aren't in the reflection prepass and don't reflect; each gets an underlog (its shape, darker, `underlog_px` lower) in the underwater layer instead. The far bank's face is drawn into the reflection prepass (as its own mirror image) so the band reflects it between the waterline and the bank's reflection; the far bank's shadow is drawn over the logs (`draw_floating`); and in the main pass a player on a river's bottom row is clipped (scissor) at the river's bottom edge (`Client::near_bank_clip`), so the near bank hides what of them hangs past it, as it does the logs; nothing is redrawn over them, so whatever is on the bank stays. After the reflection band (which bends with the slope too, a `Road Toads:` change to `mirror.fs`), the surface pass draws darker patches drifting with each row's current and pushed by the ripples, then crests, troughs and foam. Flat water still wobbles. `set water off` turns it all off, `set water_debug` shows raw heights. **River life** (`windows/src/river_life.rs`, `RiverLifeConfig`): weeds (long ribbons of rope stalks from `windows/src/grass.rs`, ported from Crunda's grass, lying along the current with a wave travelling along them, moved by the water's slope and splashes) and fish shadows under the surface (in the underwater layer), water striders on it (after the surface pass, under the logs); weeds, fish and striders are spawned per river row as it comes onto the grid, seeded from the map seed, round and row, and scatter from the water's `splashes()`.

**Grass** (`windows/src/grass.rs`, `GrassConfig` in `effects.ini`; scene `grass_walk`). `GrassStalk` is Crunda's grass stalk: a rope chain (`rope.rs`) from a pinned root, stood up each tick by a push along its rest direction that weakens up the stalk. `GrassField` grows patches of bushes (fans of short stalks from one root) on `Path` rows as they come on screen (seeded from the map seed, round and row; one `RopeWorld` per row, dropped when it leaves), ticked in `Client::tick` after the water: a rolling breeze, swept along by players moving past (from a point `player_offset` from them) and pushed where they land, swept along by passing cars (movement from last tick's car positions, by order). Drawn as pixel lines after the background, under the entities, and into the reflection prepass. The riverbed weeds use the same stalks.

**Gore** (`windows/src/gore.rs`, `GoreConfig` in `effects.ini`, shader `gore.fs`; scene `gore_splat`; `set gore off`): each corpse gets a blood splat, seeded from where it lies: droplets pooled under it and sprayed out (along the lane the car was driving, on a road), skidding to a stop and leaving smaller droplets behind, wobbling as they settle, with specks (pixels and short dashes, not in the field) thrown around and over it. They're metaballs (Crunda's idea, `metaball.fs`), drawn as a field so separate splats merge: `Client::draw_gore_prepass` adds each droplet's soft bump into a screen-sized target, and `draw_ground` draws it through `gore.fs` (a dark rim on the edge pixels, the body, a faint highlight on the thick part's edge facing the light, `set gore_flat` for none; the threshold moved by fixed world-pixel noise so edges are ragged), so it's under everything and bent by the heat shimmer. A splat goes with its corpse (a new round, or a rollback undoing the death).

**Wear** (`windows/src/wear.rs`, `WearConfig` in `effects.ini`; scene `wear_walk`; off by default, `set wear on` to see it): the footsteps trail, as worn paths. Each move between neighbouring tiles adds to that tile edge's count (pushes more than hops); counts are kept per tile edge over the rows on screen (anchored to world rows like the water's grid, cleared each round), on grass-coloured ground only. Each used edge is a capsule between the two tiles' foot points, wider with use; `tick` works out each pixel's level from the union (bare earth, a darker rim, a dithered fringe, edges ragged by fixed per-pixel noise) when the edges change, and `draw` (after the background, under the grass) only reads it. A busy 2x2 of tiles wears into one patch once the capsules are half a tile wide.

**Road air** (`windows/src/road_air.rs`, `RoadAirConfig` in `effects.ini`; shaders `road_air.fs` and `heat_haze.fs`; scenes `road`, `road_hop`): a small CPU fluid sim (stable fluids) per road. Each road (its lanes both ways) gets a grid the screen's width over its rows plus rows of air above and below, `cell_px` game pixels per cell, made when the road comes on screen and dropped when it leaves. Each tick: sources, buoyancy, vorticity confinement, advect velocity, pressure projection (sides and top open, bottom a wall), then carry the fumes and temperature along. Cars are moving bodies (the cells under them take their velocity; which way from last tick's car positions, by order) that heat the air and blow exhaust (fumes, heat, a jet) out of the back; hopping players pull the air round them their way and landing pushes it out; hot air rises. Drawing: `Client::draw_heat_prepass` draws the ground into the road air's target, and straight after the ground the shimmer pass draws it back over each road and its air rows (not water rows) shifted sideways by a wave scaled by the temperature; the fumes draw in three solid bands by density, under the cars and players. Tick-driven, so captures match at any tick rate. `set haze off`, `set haze_debug` (temperature red, fumes blue).

**Snow** (`windows/src/snow.rs`, `SnowConfig` in `effects.ini`; scene `snow_walk`): ice tiles start under snow drifted against the blocks and the ice's edges and thin in the open (so ice shows between the drifts and reads as ice; a row's drifts are worked out once as it comes onto the grid, from a distance transform to the nearest non-ice pixel plus smooth world noise, with a stipple where they thin out), and players sweep it away where their feet go. A grid of what each game pixel is (snow, swept, or a ridge pushed aside) over the rows on screen, anchored to world rows like the water's, reset each round; each tick a capsule along each player's path since last tick (a hop between tiles, a slide across several) is cleared on ice tiles, its edge ragged by fixed per-pixel noise. Drawn after the ice and its reflections (so swept paths show the ice and what it reflects), before the entities, in one pass: the grid is uploaded as a byte-per-pixel texture and `resources/shaders/snow.fs` colours it (two tones by tile like the checker, a rim beside swept ice, ridges). `set snow off`.

## Config System

Tunable client values live in structs hot-reloaded from `.ini` files in `windows/config/`, ported from Crunda: `config_manager.rs` (parsing, variants, the edit/flush API), `file_watcher.rs` (OS change notifications), `config.rs` (file list, registration, variants) and `config_types.rs` (the parts of Crunda's `primitives` it needs: colour parsing, `V3`, `Adsr`; plus `ConfigColor`). Keep `config_manager.rs` and `file_watcher.rs` close to Crunda's; differences are marked `Road Toads:`. Dev builds read the files from disk and reload them when they change; publish builds embed them (`include_bytes!`). Config is client-only: don't put `core` simulation values in it, since live changes would break determinism.

```rust
#[derive(Debug, Default, FieldsInspect)]
pub struct MySystemConfig {
    pub some_value: f32,
}

pub static mut g_my_system_config: MaybeUninit<MySystemConfig> = MaybeUninit::uninit();

pub fn my_system_config() -> &'static MySystemConfig {
    unsafe { g_my_system_config.assume_init_ref() }
}
```

To wire one up, put the struct next to the code that reads it, add a `[MySystemConfig]` section with one `key = value` per field to the themed ini file it belongs in, and register it with `register_config!` in `config::init_config_watcher`. New files go in `CONFIGS` in `config.rs` (which is also the load and apply order). Files are grouped by theme, not by struct:

- `rendering.ini` — `ScreenShaderConfig`, `ColorGradeConfig` (the screen shader multiplies the game by a tint: the whole picture's grade), `ReflectionConfig`, `BloomConfig`.
- `style.ini` — colours: `RowColorsConfig` (the background checkerboard), `RoadMarkingsConfig` (edge lines and the dashed centre line), `OutlineConfig` (sprite outlines: the sail cutout).
- `effects.ini` — `VisualEffectsConfig` (whiteout, shake, noise, rumble), `CameraConfig`, `ParticlesConfig` (dust, bubbles, snow, crowns), `RopeConfig` (cloth and wind), `WaterConfig` (river ripples, wakes, the underwater wobble, depth, patches), `RiverLifeConfig` (weeds, fish, striders), `GrassConfig` (grass patches on path rows), `WearConfig` (trodden ground), `RoadAirConfig` (the fluid sim over roads: fumes and the heat shimmer), `SnowConfig` (snow on the ice, swept by players), `GoreConfig` (blood splats on deaths).
- `entities.ini` — `PropsConfig` (foliage, spectators, outfit switcher spawning).
- `audio.ini` — `MusicConfig`.
- `ui.ini` — `BigTextConfig` (the winner announcement), `OffscreenConfig` (players off the screen but alive, in a bubble at its edge with an arrow to them: `windows/src/offscreen.rs`).
- `bots.ini` — `BotConfig` (how bots play: hop gaps, hesitation, room left for cars, mistakes, the search's reach and scores; copied into core's `BotParams`), `AntennaConfig` (the antenna bots wear, `windows/src/antenna.rs`: a `GrassStalk` on the head, one offset per skin).

Field types the parser handles: `f32`, `i32`, `u8`, `u32` (decimal or `0x` hex), `u64`, `usize`, `bool`, `String`, `ConfigColor`, `V2` as `(x, y)`, `V3` as `(x, y, z)`, `AARectangle` as `(x, y, w, h)`, `Adsr` as `attack | decay | sustain | release`, `froggy_rand::FroggyGenArgs` as `(min, max) n` (the sum of `n` uniform samples, so `n = 1` is uniform and larger `n` bunches towards the middle; sample with `rand.gen_args(key, args)`), and `Vec<String>` (set by index: `names[0] = foo`). Anything else is skipped with an error. Every field needs a sane `Default`. Colour fields are `ConfigColor`, which wraps a raylib `Color` (alpha allowed) because raylib's `Color` has no `Default`: it defaults to pink and turns pink when its value fails to parse, so a missing or broken colour shows on screen, and derefs to the raylib colour (`*cfg.grass_0`). Prefer a `FroggyGenArgs` range over a hard-coded `min + gen_unit * span` when adding randomness. Colours are palette names (`RED`), `lerp(A, B, t)` (nests) or 6 digit hex without `#`: `#` and `;` start a comment anywhere on a line. **Write config colours as palette names or lerps, not hex**, as Crunda does, so the look comes from one small palette: the `pub const` colours in `windows/src/main.rs` (listed in `NAMED_COLORS`, `config_types.rs`): PICO-8's, the board's (`GRASS`, `PATH`, `RIVER`, `RIVER_DARK`, `ROAD`, `ICE`) and the characters' (`FROG`, `DUCK`, `WOSH`... one per `PlayerSkin`, also `Skin::color`). `python scripts/find_color_lerps.py <hex>` gives the nearest blend of one colour; without an argument it rewrites any hex left in `windows/config/*.ini` (`--dry-run` to see). It leaves the characters' colours out of its blends (water as a lerp of `SNAKE` would be unreadable); use them by hand. Colours in code use the palette too (`lerp_color_rgba` of palette colours). A line that fails to parse logs an error and leaves the field as it was.

Override a key with a variant suffix: `some_value&crt:off = 0.0` applies only while variant `crt` is `off`. Set variants from the console with `set <key> [value]` (value defaults to `true`), remove with `clear <key>`, and list with `get`. Every overridden key needs a plain base line earlier in load order, since values are not reset between reloads. Cache `let cfg = my_system_config()` once at the top of hot functions.

When moving a constant into config, keep the value exactly and check captures are pixel-identical before and after.

## Key Principles

- **Unsafe is OK**: single-threaded game, unsafe statics are the standard pattern for globals.
- **Deterministic randomness**: use `FroggyRand`, not `rand`.

## Code Style and Development Principles

Prefer simplicity and concrete code over abstraction and hypothetical extensibility.

- **Avoid lambdas/closures**, including in tests. Use named functions, explicit `for` loops, and `if let` / `match` instead of closure-based combinators such as `is_some_and`, `map`, or `filter_map`. Do not introduce callback-only APIs for ordinary state access. Keep closures limited to cases where an existing external API requires captured state.
- **Avoid defining new custom traits.** Prefer concrete structs, enums, free functions, and inherent methods. For a known set of cases, use explicit enum variants and dispatch rather than creating a generic framework. Implementing or deriving existing traits (such as `IsEntity` or serde traits) remains the normal way to integrate with the project.
- **Shape data and APIs around actual use.** Prefer plain structs, enums, collections, and entity IDs that match the game. Some duplication is better than premature abstraction; do not add generic helpers or extensibility layers for hypothetical future requirements.
- **Handmade-style data.** Design around the data and what the machine does with it. Prefer flat arrays indexed by integers over string-keyed maps; resolve names to indices once at load/edit time and keep names only at file and UI boundaries. Compute and validate once, not per frame. Don't layer defensive checks: bad file/config data logs and falls back rather than panicking; assert only real programmer invariants.
- **Use plain `pub`, not scoped visibility.** This is a small, single-team game, not a library. Don't add `pub(crate)`, `pub(super)` or `pub(in ...)`; if something needs to be visible outside its module, make it `pub`. Leave items private only when nothing outside the module uses them.
- **Keep tests out of production files.** Put unit tests in a sibling file declared with `#[cfg(test)] mod tests;` (e.g. `foo.rs` → `foo/tests.rs`); as a child module it can still read private state. Do not add test-only fields, counters, wrappers or `#[cfg(test)]` statements to production code — assert on the existing internal data structures instead.

Apply these preferences to new and rewritten code. Existing uses are not a mandate to copy the pattern, or a reason for an unrelated repository-wide refactor.

## Annotation Tags

`@FIXME` known bug to fix; `@Hack` works but ugly; `@Cleanup` refactor candidate; `@Perf` slow path; `@Fragile` easy to break; `@Incomplete`/`@TODO` unfinished.
