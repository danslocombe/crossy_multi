# Scenes: one format for tests, places, captures and replays

Status: built December 2026 (one commit, on its own branch `scenes` from `main`, so it can be rebased onto
whatever else is in flight).

## Why

Before this there were four overlapping ways to get the game into a known situation and look at it:

| System | How it described the situation | What it captured |
|---|---|---|
| Screenshot mode (`--screenshot`, `--input-file`) | Its own `press`/`repeat` script | Window frames at fixed ticks |
| Functional tests (`--test file.rtt`) | Input tracks per controller | `capture <tick>` lines, framebuffer only |
| A `goto` console command (on the river branch) | A table of seeds in Rust | Nothing |
| `shots.py` (on the river branch) | A Python table of scenes | Generated `.rtt` files |

Two problems came out of using them for visual work:

- **Timing.** Captures were fixed tick numbers. A seed or timing change moves the moment you care about (a
  drowning, a landing on a log) and the capture misses it.
- **Context cost.** Every look is an image, and large images are expensive for an agent to read. Most looks were
  just checking that nothing changed, or where.

## The idea

**Everything is a scene: one `.rtt` file.** A scene says where the game starts (seed, start point, controllers),
what the players press (one track per controller), and names the moments worth looking at (**marks**). Functional
tests, the places `goto` takes you, visual checks and recordings are all scenes, in one folder
(`windows/tests/scenes/`), with one set of names.

**Marks are what scenes add to the test input format.** A mark is a named moment:

```
mark go 1                       # a tick
mark drown on death p1          # the tick p1 dies
mark second_hop on hop p1 2     # p1's 2nd hop
```

`mark <name> <tick>` or `mark <name> on <event> [p<N>] [<n>]`, where the event is one the test JSON already
reports (`hop`, `death`, `push`, `join`, `leave`, `round_won`, `game_won`, `skin`, `state`, `title_left`, `fly`, `golden_fly`).
That's deliberately as far as the format goes: no conditions, no expressions. Anything more belongs in the
Python that reads the JSON.

**What to capture is decided when running, not in the file:** a list of marks, each optionally `+N` ticks
after it (`drown`, `drown+8`). Event marks follow the event, so a capture still lands on the drowning if the
drowning moves. Two classes:

- **pixel** (default): the 160x160 framebuffer, before the screen shader. Small and cheap to look at.
- **screen**: after the screen shader (CRT, bloom), rendered offscreen at 1000x800 with default settings,
  so it's the same in hidden test runs and doesn't depend on the window or anyone's saved settings.

A region (in framebuffer pixels) crops either class to the part that matters.

**Text before images.** The runner reports in text first: which captures exist, which marks never happened,
and when comparing two runs, how many pixels changed and where. Images are for when the numbers are surprising.

## Using it

In the game's console (dev builds):

| Command | Does |
|---|---|
| `goto` | Lists the scenes. |
| `goto <scene>` | Restarts on the scene's seed and start point. No inputs are played. |
| `goto <scene> <mark>[+N]` | Same, then replays the scene's inputs as fast as possible up to that moment and hands you control immediately (arrows as p1, then wasd, pads, in join order). |
| `play <scene>` | Restarts and plays the scene's inputs at real speed, then hands you control. `stop` ends it early. |

From the command line:

```
roadtoads.exe --test windows/tests/scenes/drown_splash.rtt --capture drown,drown+8 [--screen] [--region 20,56,120,48]
roadtoads.exe -c "goto water"            # straight into a scene
```

The runner (`windows/tests/scenes/scenes.py`):

```
python windows/tests/scenes/scenes.py list
python windows/tests/scenes/scenes.py run drown_splash --capture drown,drown+8 --tag before
python windows/tests/scenes/scenes.py compare before after          # text report
python windows/tests/scenes/scenes.py compare before after --sheet  # plus an image of what changed
python windows/tests/scenes/scenes.py find-crossing rt10            # hop timings that land on logs
```

Captures go to `tmp/scenes/<tag>/<scene>/<mark>[_N].<class>.png` (`_N` for `+N`: some tools choke on `+` in
file names); `--sheet` on `run` adds a contact sheet.

Functional tests are unchanged apart from where their files live: the Python tests in
`windows/tests/functional/` look scenes up by name.

## What changed from before

- `.rtt` files moved from `windows/tests/functional/` to `windows/tests/scenes/`.
- The `capture <tick>` directive is gone; use a mark and `--capture`.
- `--input-file` (the `press`/`repeat` format) is gone; write a scene and use `--test`, `goto` or `play`.
- `--screenshot` stays for live captures of the window ("run N ticks, capture, exit").
- The console only opens in dev builds. Dev command line flags are still ignored in publish builds; the scene
  folder isn't shipped.

## Rules for scenes

- A scene's seed is coupled to map generation. Scenes that exist for a place (`water`, `rivers`, `road`,
  `ice`) are checked by a unit test (`windows/src/scene/tests.rs`) that regenerates the map and checks the
  feature is still there.
- Prefer event marks to tick marks for anything that depends on timing.
- Name scenes for what they show (`drown_splash`, `log_hop`), not for the system being worked on.

## Code

- `windows/src/scene.rs`: parsing (`Scene`, `Mark`, `CaptureSpec`), finding scene files, and playback in the
  live game (`goto`, `play`, `stop`).
- `windows/src/functional_test.rs`: test mode (`--test`), the JSON, event detection (`EventWatcher`, shared
  with playback so marks resolve the same way everywhere), and resolving `--capture` against marks.
- `windows/src/main.rs`: pixel and screen captures.
- `windows/tests/scenes/`: the scenes, `scenes.py`. `windows/tests/functional/rt.py`: the Python test helpers.
