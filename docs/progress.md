# Crunda port and tooling: progress

December 2026, branch `multiplayer-replay-plan` (pushed; not merged to `main`). `AGENTS.md` is the
day-to-day reference; this is the record of what changed and why.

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
| 6 | Crunda's composite CRT shader (`composite.fs`, `screen_shader.rs`) with every value in `rendering.ini`; RGB grille sized in screen pixels for the 160px framebuffer. Looks as variants: `classic` (default, the original look), `crunda`, `soft`. | `197141f`, `5c18adc` |
| 7 | Water reflections: Crunda's reflection prepass and `mirror.fs`. A band under the top edge of each river mirrors the far bank; the prepass draws sprites only over a transparent background so the water stays clean; the lobby raft draws on top. Looks as variants: default, `wave`, `mirror`, `dither`, `off`. | `4926aa2`, `20f4e99`, `ffebf5a`, `c0caf91` |

The earlier multiplayer investigation (`575ec68`, `docs/multiplayer*`) is on the same branch. The replay-first
prototype that followed it (the `replay/` crate and the `replay` console command) is in a local stash
(`stash@{0}`), not on GitHub; it predates the console and `main.rs` changes and won't pop cleanly.

## Where things are

| Area | Files |
|---|---|
| Launch flags | `windows/src/launch_args.rs` (all flags documented at the top) |
| Console | `windows/src/console.rs` (commands), `console_lib.rs` (Crunda's) |
| Config | `windows/src/config.rs`, `config_manager.rs`, `config_types.rs`, `file_watcher.rs`; values in `windows/config/{rendering,style,effects,entities,audio,ui}.ini` |
| Scripted input and recording | `windows/src/scripted_input.rs`, `input.rs` (real devices gated / recorded) |
| Functional tests | `windows/src/functional_test.rs`; `windows/tests/functional/` (`rt.py`, `*.rtt`, `test_*.py`); spec in `docs/functional-tests-spec.md` |
| Frame | `draw_game` in `main.rs`: reflection prepass, `Client::draw` into the 160x160 framebuffer, screen shader to the window |
| Screen shader | `windows/src/screen_shader.rs`, `windows/resources/shaders/composite.fs` |
| Reflections | `windows/src/reflection.rs`, `windows/resources/shaders/mirror.fs` |

## How to use it

```
cargo build --manifest-path windows/Cargo.toml --no-default-features      # dev build, no Steam
python -m unittest discover -s windows/tests/functional -v                # functional tests
python windows/tests/functional/rt.py windows/tests/functional/car_death.rtt --map
windows/target/debug/roadtoads.exe --record tmp/game.rtt --seed rec1 --start lobby
windows/target/debug/roadtoads.exe --seed rt10 -c "start_round 2" "set water wave" "set look soft"
```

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
- **Never ask the map for rows below y = 20.** It generates forever.
- The Steam and no-Steam builds write the same exe; build `--no-default-features` before running tests.
