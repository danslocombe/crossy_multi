# Road Toads

A couch multiplayer arcade game: up to a handful of toads (and birds, ducks, snakes...) race up an endless crossy-road style map of roads, rivers and ice; last one alive wins the round, first to three round wins takes the game. Rust, rendering and audio through raylib. Shares its framework lineage with Crunda (`D:/crunda_web`), but the codebases are deliberately separate: port code across, don't share it.

This file is the shared guidance for every coding agent. `CLAUDE.md` only imports it.

## Project Structure

- `/core` (`crossy_multi_core`) — the deterministic game simulation: `GameState`, `Timeline`, the rules state machine (`crossy_ruleset.rs`), map generation (`map/`), players. No raylib.
- `/windows` (`roadtoads`) — the native game client: raylib rendering, audio, input, menus, console. The shipping game.
- `/web-client`, `/web-server` — the older browser multiplayer client (wasm) and its server. Not actively maintained; see `docs/multiplayer-reassessment/` for the multiplayer investigation.
- `/map_benchmark` — map generation benchmark.
- `/docs` — design notes and plans (`docs/multiplayer-reassessment`).
- `/sprs` — Aseprite sources. Exported PNGs live in `windows/resources/sprites/`.
- `/storepage`, `/gifs` — marketing material.
- `/tmp` — scratch output (screenshots etc.), ignored by git.

There is no Cargo workspace: each crate has its own manifest and `Cargo.lock`.

## Building and Running

Run cargo from `windows/` (or pass `--manifest-path windows/Cargo.toml`).

- `cargo build --no-default-features` — dev build without Steam (no `steam_api64.dll` needed). Prefer this for agent work.
- `cargo build` — default features are `demo` and `steam`; running needs `windows/dependencies/steam_api64.dll` next to the exe or on `PATH`.
- `prepare_build.bat` — release build with `publish,demo,steam` into `windows/builds/`.

Resources (sprites, sounds, fonts, shaders) live in `windows/resources/`, found at startup by `resource_dir.rs`: next to the exe, then up from `target/<profile>/`, then relative to the working directory. A resource dir is marked by `roadtoads.resource_info`. Shaders are in `windows/resources/shaders/`.

raylib comes from `raylib-sys` on the `unstable` branch of `github.com/danslocombe/raylib-rs`, the same source as Crunda. For local raylib work, swap to the commented path dependency in `windows/Cargo.toml`.

The game ticks once per frame and must run at 60fps; `update_frame_pacing` in `main.rs` uses vsync on 60hz monitors and a software cap otherwise.

## Dev Launch Arguments and Console

Arguments (parsed in `windows/src/launch_args.rs`; everything but `--debug` is ignored in publish builds):

- `--debug` — show console log lines on screen.
- `--seed <seed>` — fixed map seed (otherwise random per launch).
- `--screenshot <frames>`, `--screenshot-interval <n>`, `--screenshot-dir <dir>`, `--screenshot-framebuffer` — capture frames then exit. See `.github/skills/screenshot/SKILL.md`.
- `--input-file <path>` — scripted presses (`windows/src/scripted_input.rs`): `press <device> <dir> <frame>`, `repeat <device> <dir> <first_frame> <every> <count>`; devices `arrows`, `wasd`, `pad0`..`pad3`.
- `-c <command> <command> ...` — console commands run before the first frame, one per argument. Must be last.

The in-game console opens with backtick. It's ported from Crunda's `client_lib/console_lib.rs` into `windows/src/console_lib.rs`; keep that file close to Crunda's so later changes port across. It has cursor editing, history (Up/Down, saved to `console.history`), Tab argument autocomplete (`AutocompleteHandler`), and appends everything it prints to `log.txt`; both live in the settings storage folder (`%APPDATA%/crossy`, `~/.crossy` on Linux). Commands are registered in `init_console` in `windows/src/console.rs` as `fn do_x(args: &[&str], client: &mut Client)`; `help` lists them. Useful ones:

- `start_round [players]` — leave the title screen, join players bound to arrows, wasd, pad0.. and run the simulation (lobby bypassed, no inputs) until the round starts. Lowers `min_players` if fewer players are requested.
- `skip_title`, `lobby [seed]`, `restart`, `new [seed]`, `win [player]`, `min_players <n>`, `add_player`, `skin [player] <skin>`, `debug`, `trailer_mode`.
- `start_recording <name>` / `stop_recording` — dump framebuffer PNG frames to `gifs/<name>/`.

## Architecture

- **Simulation (`core`)**: `Timeline` holds a history of `GameState`s; `Timeline::tick(Some(PlayerInputs), TICK_INTERVAL_US)` simulates one 60hz tick. `GameState::rules_state.fst` (`CrossyRulesetFST`) is the game flow: `Lobby` → `RoundWarmup` (countdown) → `Round` → `RoundCooldown` → ... → `EndWinner` / `EndAllLeft`. `GameConfig` (`minimum_players`, `required_win_count`, `bypass_lobby`) lives on the rules state. The map is generated lazily from the seed per round.
- **Client (`windows`)**: `Client::tick` reads input (`PlayerInputController` binds each local device to a `PlayerId`), ticks the timeline, then updates local visual entities (`EntityManager`: `PlayerLocal`s, cars, logs, props, dust, bubbles, crowns...) from the simulation state. `Client::draw` draws into a 160x160 render texture; `main.rs` draws that to the window through the screen shader (`resources/shaders/pause.fs`: CRT jitter, curvature, vignette). Tunable values are in config, see Config System.
- **Input** comes only from `windows/src/input.rs` (keyboard, raylib gamepads, Steam Input when enabled). Scripted input is injected there.

## Determinism

Everything in `core` simulation must be deterministic: the same seed and inputs must give the same states, which any replay or networking work relies on.

- Use `FroggyRand` (input hashing), seeded from simulation state; never `rand`, `std::time` or system entropy inside the simulation.
- Client-side visual randomness should also come from `FroggyRand` keyed off ticks/positions, so screenshot runs with a fixed `--seed` and `--input-file` are repeatable frame for frame.
- `core` uses froggy-rand 0.2.1 from crates.io (`gen_unit` returns `f64`); the client uses the git version Crunda uses (`f32` `gen_unit`, `FroggyGenArgs`, a different hasher). They are separate crates to Cargo and no `FroggyRand` crosses between them. Don't move `core` to the git version: its output differs, which would change every seed's map and break replays.
- Check that a run with a fixed `--seed`, `--input-file` and `--screenshot-framebuffer` still gives identical framebuffer captures before and after a change that shouldn't affect gameplay.

## Rendering Principles

**Drawing doesn't change state.** `Client::draw` and every `IsEntity::draw` take `&self` and change nothing: no timers, animation steps, particle spawns or camera writes, so a frame can be drawn more than once (e.g. a reflection prepass). Visual-only animation goes in `IsEntity::tick_visuals`, which `Client::tick` runs once per tick after the simulation and pruning (also on the title screen), and never while paused. Values derived purely from existing state (e.g. a car's animation frame from its position) can be computed in `draw`.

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

- `rendering.ini` — `ScreenShaderConfig`.
- `style.ini` — colours: `RowColorsConfig` (the background checkerboard).
- `effects.ini` — `VisualEffectsConfig` (whiteout, shake, noise, rumble), `CameraConfig`, `ParticlesConfig` (dust, bubbles, snow, crowns), `RopeConfig` (cloth and wind).
- `entities.ini` — `PropsConfig` (foliage, spectators, outfit switcher spawning).
- `audio.ini` — `MusicConfig`.
- `ui.ini` — `BigTextConfig` (the winner announcement).

Field types the parser handles: `f32`, `i32`, `u8`, `u32` (decimal or `0x` hex), `u64`, `usize`, `bool`, `String`, `ConfigColor`, `V2` as `(x, y)`, `V3` as `(x, y, z)`, `AARectangle` as `(x, y, w, h)`, `Adsr` as `attack | decay | sustain | release`, `froggy_rand::FroggyGenArgs` as `(min, max) n` (the sum of `n` uniform samples, so `n = 1` is uniform and larger `n` bunches towards the middle; sample with `rand.gen_args(key, args)`), and `Vec<String>` (set by index: `names[0] = foo`). Anything else is skipped with an error. Every field needs a sane `Default`. Colour fields are `ConfigColor`, which wraps a raylib `Color` (alpha allowed) because raylib's `Color` has no `Default`: it defaults to pink and turns pink when its value fails to parse, so a missing or broken colour shows on screen, and derefs to the raylib colour (`*cfg.grass_0`). Prefer a `FroggyGenArgs` range over a hard-coded `min + gen_unit * span` when adding randomness. Colours are palette names (`RED`), `lerp(A, B, t)` (nests) or 6 digit hex without `#`: `#` and `;` start a comment anywhere on a line. A line that fails to parse logs an error and leaves the field as it was.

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
