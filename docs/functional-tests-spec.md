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
  per test, several in parallel. Local only, no CI. Each test shows up as its own result with the game's output on failure.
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

Metadata, then one input track per controller, then expectations. One directive per line, `#` comments.

```
# p1 hops into traffic and dies; p2 survives and wins round 1.
seed car_death_1
ticks 700
controllers 2
start round

p1: 9 w8*6
p2:

by 120 dead p1
at 120 alive p2
by 400 state RoundCooldown
by 700 wins p2 1
at 700 round 2
```

### Metadata

| Directive | Meaning |
|---|---|
| `seed <seed>` | Required. The map seed. Fixed seeds tie tests to map generation on purpose: a generation change shows up as failing tests, which are checked and re-recorded with `--trace`. |
| `ticks <n>` | Required. Run length; the run stops after tick `n` and any `by` not yet met fails. |
| `controllers <n>` | Required, 1 to 6. Track `pN` is bound to the Nth device in join order: arrows, wasd, pad0..pad3. |
| `start title \| lobby \| round` | Where tick 1 begins. `title`: the real title screen (an `x` press moves on). `lobby`: the title is skipped; players join with their first press, as in real play. `round`: `start_round <controllers>`, so tick 1 is the first tick of round 1 with every controller joined. Default `lobby`. |
| `command <console command...>` | Run a console command before tick 1, after `start` (in order), e.g. `set <variant> <value>`. |

### Tracks

`p<N>: <tokens>` gives controller N's inputs from tick 1. A controller with no line, or an empty one, presses
nothing.

A token is `<buttons><wait>`: the buttons are pressed on the current tick, then the track waits `<wait>` ticks
before its next token, so a token takes `1 + wait` ticks.

- Buttons: `w` `a` `s` `d` for up, left, down, right, and `x` for action. Several letters press several buttons on
  the same tick.
- Wait: a number, default 0 (`a` is `a0`). A token with no buttons is a pure wait: `30` idles for 30 ticks.
- Repeats: `w8*6` repeats a token 6 times; `(a2 d2)*3` repeats a group.
- Spaces between tokens are optional: `a10as0x10` and `a10 as0 x10` are the same.

`a10as0x10`: tick 1 left; ticks 2-11 idle; tick 12 left and down; tick 13 action; ticks 14-23 idle; then
nothing.

A press is one tick of the key going down, which is what movement reads (holding a direction does nothing more
in this game). With two directions on the same tick the device read takes one in its usual priority (left,
right, up, down), as a real keyboard would; the game's input is one direction per tick. `x` does nothing in
gameplay today; on the title screen it is the "press any key" that moves on, and it will be menu select if menu
tests are added.

A track that runs past `ticks` is a script error. Tracks drive `scripted_input` (pressed buttons per device per
tick), so with `start lobby` a controller's first press joins its player, exactly like real play.

Phase 2 (monkey testing): `p<N>: random <seed> <every>` presses a random direction every `every` ticks.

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
| `joined pN` / `not_joined pN` | Controller N's device has a player (the runner reads the device → `PlayerId` binding from `PlayerInputController`). |
| `alive pN` / `dead pN` / `not_in_game pN` | `fst.get_player_alive(id)`. |
| `at_pos pN <x> <y>` | The player is stationary at grid `(x, y)`. |
| `moving pN` | The player is mid-hop. |
| `pushed pN` | The player is being pushed (`MovingState::push_info.pushed_by`). |
| `wins pN <n>` | `fst.winner_counts()` for the player is `n`. |
| `winner pN` | `fst` is `EndWinner` with that player. |
| `skin pN <skin>` | The client's `PlayerLocal` has that skin. |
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
t=10    p1 hop up (7,8)->(7,7)
t=118   p1 died (road, (7,3))
t=240   state RoundCooldown
t=480   p2 wins round 1 (1 win)
t=480   state RoundWarmup (round 2)
```

Events: fst variant and round changes, joins and leaves, hops (start and end position), pushes, deaths (with
the row type: road, river, off screen), wins, skin changes, crowns. The trace is the main tool for writing a
test: run the inputs with `--trace`, read off the ticks, write expectations with some slack (`by` rather than
`at` where a tick or two of drift wouldn't be a bug).

Phase 2: golden traces. `trace_golden` in a test compares the whole trace with a checked-in
`<test>.trace` (`--bless` to update), for broad "nothing changed" coverage of a long scripted game.

## Determinism check

`determinism` in a test file makes the harness run it twice (two processes) and fail if the event traces
differ. The monkey test runs this way.

## First tests

Seeds are picked by running with `--trace` until the map gives the wanted situation, then frozen in the file.

| Test | Script | Expectations |
|---|---|---|
| `title_to_lobby` | `start title`; p1 presses `x`. | `title` until the press, then `state Lobby`, `not title`. |
| `lobby_join` | `start lobby`, 3 controllers pressing at different ticks. | `players` goes 1, 2, 3 at the right ticks; each `joined`. |
| `lobby_drown` | `start lobby`; p1 joins and hops down into the lobby river. | `by` the hop end: `not_joined p1`, `players 0`. |
| `lobby_raft_start` | `start lobby`; two players walk onto the raft. | `by`: `state RoundWarmup`, `round 1`. |
| `car_death` | `start round`, 2 controllers; p1 hops up into traffic. | `dead p1`, `alive p2`, `corpses 1`, then `RoundCooldown`, `wins p2 1`, round 2 starts. |
| `river_drown` | A seed with a river near the start; hop into the water off the logs. | `dead`, no corpse (drownings leave bubbles). |
| `push` | `start round`; two players side by side, one hops into the other. | `pushed`, the pushed player's position moved by one. |
| `game_winner` | `start round`; the same player wins three rounds. | `winner p2` then `state Lobby`, `crowns`. |
| `screen_kill` | `start round`; one player hops up steadily, the other stays. | The idle player dies off the bottom of the screen. |
| `monkey` | `start round`, 4 controllers on `random` for 6000 ticks, `determinism`. | No panic; identical traces. |

## Implementation plan

1. `--ticks-per-frame`, tick numbering, and the test-mode switches (input isolation, default settings, no
   file writes, hidden window, no pacing). Check existing captures are unchanged at N=1.
2. `scripted_input` holds buttons per device per tick (directions plus action), with the action wired to the
   title screen's "any key".
3. `windows/src/functional_test.rs`: parse the test file (metadata, tracks, expectations), feed the tracks to
   `scripted_input`, evaluate expectations after every tick, report. `PlayerInputController::player_for_device`
   for `pN` lookups.
4. Event trace (`--trace`).
5. `windows/tests/functional.rs` harness, then the first tests above.
6. Snapshots, `determinism`, `random` tracks, golden traces.

Roughly 600-900 lines, most of it the test file parser and the condition evaluator. No `core` changes.

## Decisions

- One process per test, run in parallel by the harness. No client reset or global resets needed.
- No CI for now; tests run locally (they need a GPU context).
- Fixed seeds. Tests are deliberately coupled to map generation and its percentages, so they also guard seed
  stability; a generation change means re-recording the affected tests.
- No menu or pause tests for now.

## Open questions

- Should test mode also enable checks that are too slow for normal play (e.g. comparing client entities against
  simulation state every tick)?
