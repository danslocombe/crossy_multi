# Functional tests: spec

Status: implemented (`windows/src/functional_test.rs`, `windows/tests/functional/`). Input files are scenes
(`windows/tests/scenes/`, shared with `goto`/`play` and visual captures; see `docs/scenes.md`), which added marks
and `--capture` and replaced the `capture <tick>` directive and `--input-file`. `AGENTS.md` has the
short version; this is the design.

## Goal

Play the real game client (the `roadtoads` binary: input controller, `Client::tick`, entities, drawing) from a
file of scripted controller inputs, fast, and export what happened as JSON. Tests are Python scripts that run
the binary and assert on the JSON: a player died at tick X, a player won at tick Y, the round advanced.

What this catches that nothing else does today:

- Client-side regressions: input mapping and buffering, joining, the device → player binding, round
  transitions as the client sees them, entity side effects (corpses, crowns, outfit switches).
- Panics anywhere in tick or draw code.
- Determinism regressions (the same input file must always give the same JSON).
- Changes to map generation for a seed: tests use fixed seeds, so they are deliberately coupled to generation
  and its percentages, and double as a check that seeds stay stable. A generation change means re-recording
  the affected tests.

Non-goals (for now): testing core rules in isolation (the stashed `replay` crate's job), pixel-exact visual
testing, using the menus (a scene can open one over a networked game: `at 300 menu on`), CI (tests run locally; they need a GPU context).

## Pieces

| Piece | What |
|---|---|
| Input file (`.rtt`, UTF-8) | Metadata and one input track per controller. Nothing else: no assertions. |
| `roadtoads --test <file.rtt> --json <out.json>` | Plays the file in test mode, writes the JSON, exits. |
| `windows/tests/scenes/*.rtt` | The input files (scenes), found by name. |
| `windows/tests/functional/rt.py` | Python helpers: build/locate the binary, run a file, load the JSON, query it. |
| `windows/tests/functional/test_*.py` | The tests, plain `unittest`. |

```
cargo build --manifest-path windows/Cargo.toml --no-default-features
python -m unittest discover -s windows/tests/functional -v
```

One process per test run. Tests are independent; `unittest` runs them one after another (a 700-tick test is
about 2s, mostly startup).

## Input file

One directive per line, `#` starts a comment.

```
# p1 hops into traffic and is run over; p2 stands still.
seed car_death_1
ticks 700
controllers 2
start round
p1 9w8w8w8w8w8w8
p2
```

| Line | Meaning |
|---|---|
| `seed <seed>` | Required. The map seed. |
| `ticks <n>` | Required. The run stops after tick `n`. |
| `controllers <n>` | Required, 1 to 6. Track `pN` is the Nth device in join order: arrows, wasd, pad0..pad3. |
| `start title` / `start lobby` / `start round` | Where tick 1 begins. `title`: the real title screen (an `x` press moves on). `lobby`: title skipped; each controller joins with its first press, as in real play. `round`: every controller joined (`start_round`), tick 1 is the first tick of round 1. `net`: a networked game against bots in the same process (`--net-loopback`, one player per peer, straight into a round), the tracks driving this window's player; `--net-*` arguments set the link, and the JSON's `net` has the session's numbers. |
| `command <console command...>` | Optional, run before tick 1 after `start`, e.g. `set <variant> <value>`. |
| `at <tick> <console command...>` | Optional, run just before that tick, e.g. `at 120 lobby` (a new game in the middle of a round). |
| `mark <name> <tick>` / `mark <name> on <event> [p<N>] [<n>]` | Optional. A named moment: a tick, or the nth (default first) event of a type (for a controller). The JSON reports each mark's tick; `--capture <mark>[+N],...` saves captures there. See `docs/scenes.md`. |
| `p<N> <track>` | Controller N's presses. A missing or empty track presses nothing. |

Tracks are a sequence of `<buttons><wait>` tokens starting at tick 1: the buttons are pressed on the current
tick, then the track waits `<wait>` idle ticks, so a token takes `1 + wait` ticks.

- Buttons: `w` `a` `s` `d` (up, left, down, right) and `x` (action). Several letters press several buttons on the
  same tick.
- Wait: a number, default 0 (`a` is `a0`). A token with no buttons is a pure wait: `30` idles 30 ticks.
- Spaces between tokens are optional.
- No repeat syntax: everything is presses, so a run of presses is written out (`a0a0a0`).

`a10as0x10`: tick 1 left; ticks 2-11 idle; tick 12 left and down; tick 13 action; ticks 14-23 idle.

A press is one tick of the key going down, which is what movement reads. With two directions on one tick the
device read takes one in its usual priority (left, right, up, down), like a real keyboard; the game's input is
one direction per tick. `x` does nothing in gameplay today; on the title screen it is the "press any key".
A track longer than `ticks` is an error.

## Test mode

`--test` makes the run isolated and repeatable:

| Concern | In test mode |
|---|---|
| Real keyboard and gamepads | Ignored. Only the tracks reach the game. Console, pause and title keys are not read. |
| Settings | `GlobalSettingsState::default()`; the user's `save_state.json` is neither read nor written. |
| Console history and `log.txt` | Not written. Console output goes to stdout. |
| Audio | Muted. |
| Music clock | Frame-counted (as for captures). |
| Window | Hidden (`FLAG_WINDOW_HIDDEN`), 1000x800. |
| Frame pacing | Off: no vsync, no FPS cap. |
| Steam | Not used (tests run `--no-default-features` builds). |

Exit codes: 0 the run completed and the JSON was written, 2 the input file is malformed, 101 a panic (Rust's
default). On a panic the JSON is still written up to the last completed tick with `"panic": "<message>"`, so a
test can show what led up to it.

### Ticks and fast-forward

Everything is numbered in ticks: one `Client::tick`, one 60hz simulation step. Tick 1 is the first tick after
setup. At one tick per frame (normal play, captures) ticks and frames are the same.

`--ticks-per-frame N` (default 16 in test mode, 1 otherwise) runs N ticks per window update and draws once:

```
per frame:
    for each of N ticks:
        tick += 1
        scripted_input::set_tick(tick)
        client.tick()
        record events and state for this tick
    config::tick()
    draw the latest state once (and at any capture tick)
```

Every tick runs everything `Client::tick` runs, so results are identical at any N; that's valid because drawing
doesn't change state. `rt.py` can run a file at N=1 and N=16 and compare the JSON, and the suite does that for
every test until it's clearly stable. With no frame cap a 3000-tick run is ~190 frames: under a second plus
startup.

## JSON output

```json
{
  "version": 1,
  "input": "car_death.rtt",
  "seed": "car_death_1",
  "ticks": 700,
  "ticks_per_frame": 16,
  "completed": true,
  "panic": null,
  "controllers": [
    { "controller": 1, "device": "arrows" },
    { "controller": 2, "device": "wasd" }
  ],
  "events": [
    { "tick": 1,   "type": "state",     "state": "Round", "round": 1 },
    { "tick": 10,  "type": "hop",       "controller": 1, "from": [7, 8], "to": [7, 7] },
    { "tick": 118, "type": "death",     "controller": 1, "cause": "road", "pos": [7, 4], "moving_to": [7, 3] },
    { "tick": 240, "type": "state",     "state": "RoundCooldown", "round": 1 },
    { "tick": 480, "type": "round_won", "controller": 2, "wins": 1 },
    { "tick": 480, "type": "state",     "state": "RoundWarmup", "round": 2 }
  ],
  "states": [
    { "tick": 1, "state": "Round", "round": 1, "screen_y": 0, "title": false,
      "players": [
        { "controller": 1, "player_id": 1, "pos": [7, 8], "on_log": false, "moving": false, "pushed_by": null,
          "play": "Playing", "wins": 0, "skin": "Frog" }
      ],
      "corpses": 0, "crowns": 0, "spectators": 30 }
  ]
}
```

- Players are keyed by `controller` (the track number), which is how tests think; `player_id` is also given.
- `events`: what happened in the game comes from core's events (`crossy_multi_core::events`, see
  `docs/reactions.md`) of each newly committed frame; what only the client knows (the state shown, the title,
  joins and leaves by controller, skins) from comparing snapshots of the client before and after each tick:

| Type | Fields | When |
|---|---|---|
| `state` | `state`, `round` | The rules state (`Lobby`, `RoundWarmup`, `Round`, `RoundCooldown`, `EndWinner`, `EndAllLeft`) or round changes. |
| `join` / `leave` | `controller`, `player_id` | A controller's player appears / is removed (lobby drowning, leaving). |
| `hop` | `controller`, `from`, `to` | A player hops by input (also straight after landing). `null` for a position that isn't a tile (a log). Being pushed isn't a hop. |
| `slide` | `controller`, `from`, `to` | A hop landed on ice and the player slides on. |
| `push` | `controller`, `by` | A player is pushed by another's hop. |
| `death` | `controller`, `cause` (`road`, `river`, `screen`, `log`), `pos`, `moving_to` | A player dies (core's `kill_cause`), including drowning in the lobby (with a `leave`, and null `pos`). Mid-hop, core checks cars at the hop's target while the position only changes on landing, so a car death mid-hop has `pos` the row left and `moving_to` the row the car was on. `log`: carried off the edge on a log. |
| `round_won` | `controller`, `wins` | A round's survivor wins it (the game's last round too). |
| `game_won` | `controller` | A player has won enough rounds. |
| `skin` | `controller`, `skin` | A player takes an outfit switcher's skin in the lobby (core's `SkinChanged`). |
| `title_left` | | The title screen goes away. |

- `states` is the state after every tick (`--state-every K` thins it for long runs). It's there for anything
  the events don't cover; most tests should only need events.
- `"marks": {"drown": 54, "never": null}`: each mark's tick, null if it never happened.
- `--capture` adds `"captures": [{"capture": "drown+8", "tick": 62, "class": "pixel", "path": "..."}]` and
  `"missing_captures"` (asked for, but the mark never happened or fell after the last tick).

## Python side

`rt.py` (standard library only):

```python
import rt

class CarDeath(unittest.TestCase):
    def test_p1_dies_on_the_road(self):
        run = rt.run("car_death")                # runs the binary at 16 ticks per frame, loads the JSON

        death = run.first("death", controller=1)
        self.assertEqual(death["cause"], "road")
        self.assertLessEqual(death["tick"], 120)
        self.assertIsNone(run.first("death", controller=2))
        self.assertEqual(run.first("round_won")["controller"], 2)
        self.assertEqual(run.state_at(700)["round"], 2)
```

- `map` lists the row types seen on screen in each round (`"0"` is the lobby): `{"1": [{"y": 4, "type": "Road"}, ...]}`.
  Only on-screen rows are read, since those are already generated.
- The run's JSON defaults to `<file>.rtt.json`; `rt.py` writes to `tmp/functional/<name>/out.json` with the game's
  output in `output.txt`.

## Recording

`roadtoads --record out.rtt --seed <seed> [--start title|lobby|round] [--controllers N]` plays normally (one tick
per frame, deterministic clock) and on exit writes every press the game read from real devices as an input file
(tracks for arrows, wasd, pad0..pad3 as p1..p6; a title-screen key press is recorded as p1's `x`). Playing it back
with `--test` reproduces the game, so recordings are how skilled play and bug repros become tests.

## Python side (as built)

- `rt.run(path, ticks_per_frame=16, extra_args=[])` runs the binary (fails the test with its output on a
  non-zero exit or panic) and returns a `Run`.
- `Run.events(type=None, **fields)`, `Run.first(...)`, `Run.last(...)`, `Run.state_at(tick)`,
  `Run.player_at(tick, controller)`, `Run.rows(round)`.
- `rt.assert_same(path)` runs at N=1 and N=16 and compares; `rt.assert_deterministic(path)` runs twice.
- `python rt.py <scene> [--map]` prints the events (and rows, and marks) in a readable form, for writing tests:

```
t=1     state Round (round 1)
t=10    p1 hop (7,8)->(7,7)
t=118   p1 death road (7,3)
```

Writing a test: write the scene, run `python rt.py <scene>` (and `scenes.py run <scene> --capture ...` to look), read off what
happens, then write assertions, with some slack (`assertLessEqual`) where a tick or two wouldn't be a bug.

## First tests

| Test | Input | Assert |
|---|---|---|
| `title_to_lobby` | `start title`; p1 presses `x`. | `title_left` soon after the press, `state Lobby`. |
| `lobby_join` | `start lobby`; 3 controllers first press at different ticks. | `join` events for each at their press tick, in order. |
| `lobby_drown` | `start lobby`; p1 joins and hops down into the lobby river. | `leave` for p1 shortly after. |
| `lobby_raft_start` | `start lobby`; two players walk onto the raft. | `state RoundWarmup`, round 1. |
| `car_death` | `start round`; p1 hops up into traffic. | p1 `death` cause `road`, no death for p2, `round_won` p2, round 2 starts. |
| `river_drown` | A seed with a river near the start; hop into the water off the logs. | `death` cause `river`, no corpse. |
| `push` | `start round`; two players side by side, one hops into the other. | `push` event, the pushed player's position moves by one. |
| `game_winner` | `start round`; the same player wins three rounds. | `game_won`, back to `Lobby`, crowns. |
| `screen_kill` | `start round`; p1 hops up steadily, p2 stays. | p2 `death` cause `screen`. |
| `long_run` | `start round`, 4 controllers with long hand-written tracks. | Completes (played once; `assert_same` is checked on the short lobby and title scenes). |

## Implementation plan

1. Test mode switches, `--ticks-per-frame`, tick numbering. Existing captures unchanged at N=1.
2. `scripted_input`: buttons per device per tick (directions and action), loaded from the tracks; action wired to
   the title screen.
3. `windows/src/functional_test.rs`: parse the input file, set up (`start`), record events and states each
   tick, write the JSON (also on panic, via a panic hook). `PlayerInputController::player_for_device` for the
   controller → player mapping.
4. `rt.py` and the first tests.

No `core` changes. JSON is written by hand (or with `serde_json`, already a dependency).

## Open questions

- Should test mode also run checks too slow for normal play (e.g. client entities against simulation state
  every tick) and report them in the JSON?
