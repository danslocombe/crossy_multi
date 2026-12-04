# Functional tests: spec

Status: proposal, not implemented.

## Goal

Play the real game client (the `roadtoads` binary: input controller, `Client::tick`, entities, drawing) through
scripted inputs at known ticks, and check known outcomes: a player hit by a car dies, a drowning removes a
lobby player, rounds start and end, the winner is crowned. Run fast (many ticks per window update) so a suite of
tests takes seconds, from `cargo test` and from the command line.

What this catches that nothing else does today:

- Client-side regressions: input mapping and buffering, joining, the device → player binding, round
  transitions as the client sees them, entity side effects (corpses, crowns, outfit switches).
- Panics anywhere in tick or draw code, over long and varied runs.
- Determinism regressions in the client (the same script must always give the same result).

Non-goals (for now):

- Testing core simulation rules in isolation. That's the headless `replay` crate's job (stashed, see
  `docs/multiplayer-reassessment/replay-first-plan.md`); the two are complementary.
- Pixel-exact visual testing by default. Images depend on art and config, which change on purpose. Image
  snapshots are opt-in (see Snapshots).
- Menus and the pause screen (phase 2, they need scripted menu input).

## How it fits with what exists

- `--input-file` scripted presses (`windows/src/scripted_input.rs`) already inject input at the device read
  layer. Tests reuse that format and add setup and expectations.
- `--seed`, `-c` startup commands and `start_round` already give a fixed map and skip the title, lobby and
  countdown.
- Captures are already deterministic (frame-counted music clock), and since drawing no longer changes state,
  skipping draws doesn't change the simulation. That's what makes fast-forwarding valid.
- Config is client-only, so tuning a config value can't change a simulation outcome. Expectations on
  simulation state are therefore stable under config edits; image snapshots are not.

## Running

```
roadtoads.exe --test windows/tests/functional/car_death.test [--ticks-per-frame 16] [--trace] [--out dir]
cargo test --manifest-path windows/Cargo.toml --no-default-features --test functional
```

- `--test <file>` runs one test and exits: code 0 pass, 1 an expectation failed, 2 the script is malformed or
  the game panicked.
- `cargo test` runs `windows/tests/functional.rs`, an integration test that finds every
  `windows/tests/functional/*.test` and runs the binary (`env!("CARGO_BIN_EXE_roadtoads")`) on each, one process
  per test, several in parallel. Each test shows up as its own result with the game's output on failure.
  Running the binary as a subprocess keeps all test code out of the game and isolates the game's globals.
- `--trace` prints an event log (see Event trace), for writing tests and debugging failures.
- `--out <dir>` is where failure captures and traces go (default `tmp/functional/<test name>/`).

## Test mode

`--test` turns on test mode, which makes runs isolated and repeatable:

| Concern | In test mode |
|---|---|
| Real keyboard and gamepads | Ignored. Only scripted input reaches the game, so a key pressed during a run can't change it. Console, pause and title keys are not read. |
| Settings | `GlobalSettingsState::default()`; the user's `save_state.json` is neither read nor written. |
| Console history and `log.txt` | Not written. Console output goes to stdout. |
| Audio | Muted. |
| Music clock | Frame-counted (as for captures). |
| Window | Hidden (`FLAG_WINDOW_HIDDEN`), fixed 1000x800. |
| Frame pacing | Off: no vsync, no FPS cap. |
| Seed | Required in the test file. |
| Steam | Not initialised (tests run on `--no-default-features` builds anyway). |

### Ticks, not frames

Everything is numbered in ticks: one `Client::tick`, i.e. one 60hz simulation step. Tick 1 is the first tick
after startup commands run. With one tick per frame (normal play, captures) ticks and frames are the same, so
existing `--input-file` scripts and capture names keep their meaning.

### Fast-forward

`--ticks-per-frame N` (default 16 in test mode, 1 otherwise) runs N ticks per window update:

```
per frame:
    for each of N ticks:
        tick += 1
        scripted_input::set_tick(tick)
        client.tick()
        check expectations for this tick (stop on failure)
    config::tick()
    draw the latest state once (and capture if a capture tick fell in this frame)
```

- Every tick still runs everything `Client::tick` runs (simulation, input controller, `tick_visuals`), so
  outcomes are identical at any N. A test that passes at 16 must pass at 1; the harness runs every test at both
  N=16 and N=1 for the first few weeks to prove this, then only at 16.
- Drawing once per frame is enough to catch draw panics in practice and is valid because draws don't change
  state. Capture and snapshot ticks force a draw at exactly that tick.
- Per-frame work that reads real input (console and pause toggles, title key, Steam callbacks) is skipped in
  test mode, so nothing outside `Client::tick` depends on N.

With the frame cap off, a 3000-tick test at N=16 is about 190 frames: well under a second plus ~2s startup.

## Test file format

Line based like `--input-file`, one directive per line, `#` comments. Ticks are absolute.

```
# The arrows player hops into the first road and is run over; wasd survives and wins the round.
seed car_death_1
command start_round 2

repeat arrows up 10 9 6

by 120 dead arrows
at 120 alive wasd
by 400 state RoundCooldown
by 700 wins wasd 1
by 700 state RoundWarmup
at 700 round 2
end 700
```

### Setup

| Directive | Meaning |
|---|---|
| `seed <seed>` | Required. The map seed. |
| `command <console command...>` | Run a console command before tick 1 (in order), e.g. `start_round 3`, `skip_title`, `set <variant> <value>`. |
| `end <tick>` | Required. The run stops after this tick; any `by` not yet met fails. |

### Input

| Directive | Meaning |
|---|---|
| `press <device> <dir> <tick>` | As in `--input-file`. Devices `arrows`, `wasd`, `pad0`..`pad3`; dirs `up`, `down`, `left`, `right`. |
| `repeat <device> <dir> <first> <every> <count>` | As in `--input-file`. |
| `random <device> <seed> <first> <last> <every>` | A press in a random direction (`FroggyRand` from `seed`) every `every` ticks: monkey testing. |

A press on an unbound device joins a new player, as in real play. Players are referred to by device in
expectations; the test runner reads the device → `PlayerId` binding from `PlayerInputController`.

### Expectations

Timing forms:

| Form | Passes when |
|---|---|
| `at <tick> <cond>` | `cond` holds after tick `tick`. |
| `by <tick> <cond>` | `cond` holds after some tick ≤ `tick` (checked every tick from the start or the previous `after`). |
| `until <tick> <cond>` | `cond` holds after every tick from 1 up to `tick`. |
| `never <cond>` | `cond` never holds during the run. |
| `after <tick>` | Following `by`/`until` lines count from `tick` instead of 1. |

Conditions (state after the tick; all read from `client.timeline.top_state()` or the client, no new state):

| Condition | True when |
|---|---|
| `state <Lobby\|RoundWarmup\|Round\|RoundCooldown\|EndWinner\|EndAllLeft>` | `rules_state.fst` is that variant. |
| `round <n>` | `fst.get_round_id() == n`. |
| `players <n>` | `player_states.count_populated() == n`. |
| `joined <device>` / `not_joined <device>` | The device has a player. |
| `alive <device>` / `dead <device>` / `not_in_game <device>` | `fst.get_player_alive(id)`. |
| `at_pos <device> <x> <y>` | The player is stationary at grid `(x, y)`. |
| `moving <device>` | The player is mid-hop. |
| `pushed <device>` | The player is being pushed (`MovingState::push_info.pushed_by`). |
| `wins <device> <n>` | `fst.winner_counts()` for the player is `n`. |
| `winner <device>` | `fst` is `EndWinner` with that player. |
| `skin <device> <skin>` | The client's `PlayerLocal` has that skin. |
| `corpses <n>`, `crowns <n>` | Client entity counts (visual consequences of a death / win). |
| `title` | The title screen is showing. |
| `not <cond>` | Negation. |

On a failure the runner prints the line, the tick, the condition and the actual values, a state summary (fst,
round, every player's device, id, position, alive state, wins), the last 20 trace events, and saves the
framebuffer at the failing tick to `--out`.

### Snapshots (opt-in)

| Directive | Meaning |
|---|---|
| `capture <tick>` | Save `framebuffer_<tick>.png` to `--out` (for looking at, never compared). |
| `snapshot <tick> <name>` | Compare the framebuffer at `tick` with `windows/tests/functional/snapshots/<test>/<name>.png`; `--bless` writes it. |

Snapshots break when art or config changes, so use them sparingly, for things only visible on screen (e.g. the
winner announcement shows, the river reflection in step 7). Config variants can be pinned with `command set`.

## Event trace

`--trace` prints one line per event, found by comparing the client's view of the state before and after each
tick (no core changes):

```
t=1     state Round (round 1)
t=10    arrows P1 hop up (7,8)->(7,7)
t=118   arrows P1 died (road, (7,3))
t=240   state RoundCooldown
t=480   wasd P2 wins round 1 (1 win)
t=480   state RoundWarmup (round 2)
```

Events: fst variant and round changes, joins and leaves, hops (start and end position), pushes, deaths (with
the row type: road, river, off screen), wins, skin changes, crowns. The trace is the main tool for writing a
test: run the inputs with `--trace`, read off the ticks, write expectations with some slack (`by` rather than
`at` where a tick or two of drift wouldn't be a bug).

Phase 2: golden traces. `trace_golden` in a test compares the whole trace with a checked-in
`<test>.trace` (`--bless` to update), for broad "nothing changed" coverage of a long scripted game.

## Determinism check

`--test <file> --determinism` runs the test twice in one process (resetting the client and the global entity
id counter between runs, or as two processes from the harness) and fails if the event traces differ. The
monkey test runs this way.

## First tests

Seeds are picked by running with `--trace` until the map gives the wanted situation, then frozen in the file.

| Test | Script | Expectations |
|---|---|---|
| `lobby_join` | `skip_title`; press arrows, wasd, pad0 at different ticks. | `players` goes 1, 2, 3 at the right ticks; each device `joined`. |
| `lobby_drown` | `skip_title`; join arrows; hop down into the lobby river. | `by` the hop end: `not_joined arrows`, `players 0`. |
| `lobby_raft_start` | `skip_title`; join two players; walk both onto the raft. | `by`: `state RoundWarmup`, `round 1`. |
| `car_death` | `start_round 2`; arrows hops up into traffic. | `dead arrows`, `alive wasd`, `corpses 1`, then `RoundCooldown`, `wins wasd 1`, round 2 starts. |
| `river_drown` | A seed with a river near the start; hop into the water off the logs. | `dead`, no corpse (drownings leave bubbles). |
| `push` | `start_round 2`; two players side by side, one hops into the other. | `pushed`, the pushed player's position moved by one. |
| `game_winner` | `start_round 2`; the same player wins three rounds. | `winner wasd` then `state Lobby`, `crowns`. |
| `screen_kill` | `start_round 2`; one player hops up steadily, the other stays. | The idle player dies off the bottom of the screen. |
| `monkey` | `start_round 4`; `random` on all four devices for 6000 ticks, `--determinism`. | No panic; identical traces. |

## Implementation plan

1. `--ticks-per-frame`, tick numbering, and the test-mode switches (input isolation, default settings, no
   file writes, hidden window, no pacing). Check existing captures are unchanged at N=1.
2. `windows/src/functional_test.rs`: parse the test file, hold the expectations, evaluate them after every tick,
   report. `PlayerInputController::player_for_device` for device lookups.
3. Event trace (`--trace`).
4. `windows/tests/functional.rs` harness, then the first tests above.
5. Snapshots, `--determinism`, golden traces.

Roughly 600-900 lines, most of it the test file parser and the condition evaluator. No `core` changes.

## Open questions

- **One process per test** (simple, isolated, ~2s startup each) or one process running many tests with a
  client reset between them (faster, but every global, e.g. `g_next_id`, must reset)? Proposal: one process per
  test, run in parallel by the harness.
- **CI**: the game needs a GPU context. Windows dev machines are fine; Linux CI would need `xvfb-run` and
  Mesa. Is CI wanted now?
- **Map dependence**: round tests depend on what a seed generates, so a change to map generation breaks them
  (correctly, but noisily). A test-only way to describe the first rows (a road at row 3, a river at row 6) would
  make them robust; it needs a `core` hook, so it's left for later.
- **Menus**: scripting the pause menu and title needs `MenuInput` from the script. Phase 2.
- Should test mode also enable `debug_assert`-style checks that are too slow for normal play (e.g. comparing
  client entities against simulation state every tick)?
