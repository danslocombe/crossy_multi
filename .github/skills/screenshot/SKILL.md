---
name: screenshot
description: Capture and inspect Road Toads screenshots for visual iteration on rendering, shaders, effects and gameplay states. Use when asked for screenshots, visual comparisons, or a frame sequence.
---

# Road Toads screenshots

Read `AGENTS.md` and `docs/scenes.md` first. Run from the repository root. Build the current source first so
captures don't come from a stale exe: `cargo build --manifest-path windows\Cargo.toml --no-default-features`. Don't
launch another copy if a running game would block the rebuild; report that instead of killing the user's game.

## Scenes (the default)

A scene (`windows\tests\scenes\<name>.rtt`) is a seed, a start, scripted input and named **marks** (moments).
`python windows\tests\scenes\scenes.py list` shows them and their marks.

```powershell
python windows\tests\scenes\scenes.py run drown_splash --capture drown,drown+8,drown+30 --tag before
python windows\tests\scenes\scenes.py run drown_splash --capture drown+8 --screen        # after the screen shader
python windows\tests\scenes\scenes.py run log_hop --region 0,56,160,48 --sheet           # cropped, plus a contact sheet
python windows\tests\scenes\scenes.py compare before after [--sheet]
```

- Captures go to `tmp\scenes\<tag>\<scene>\<mark>[_N].<class>.png`. `run` prints when each mark landed and any mark
  that never happened.
- **pixel** (default): the 160x160 framebuffer. Judge pixel art, reflections, anything drawn in the game. Cheap.
- **screen** (`--screen`): after the CRT/composite shader and bloom, 1000x800 with default settings. Only for shader
  and bloom work; it costs much more to look at.
- Crop with `--region x,y,w,h` (framebuffer pixels) to the part you care about.
- `--set key=value` turns on a config variant for the run (e.g. `--set water=dither`).

**Text first.** `compare` prints, per capture, how many pixels changed and the bounding box. Open an image only when
the numbers surprise you, and then prefer `compare --sheet` (only the changed captures, cropped to the change) or a
`--region` crop over full frames.

If no scene shows what you need, write one: copy a close scene, change the seed or presses, add marks (prefer event
marks: `mark x on death p1`, `mark y on hop p1 3`). `python windows\tests\functional\rt.py <scene>` prints what
happens (hops, deaths, marks) so you can place them. `scenes.py find-crossing <seed>` finds hop timings that land on
logs. Places to start from: `water`, `rivers`, `road`, `ice`, `lobby`.

## Live window captures

For things test mode can't show (the pause menu, window scaling, real-time behaviour), capture the running window:

```powershell
$outputDir = Join-Path $PWD.Path ("tmp\screenshots\" + [guid]::NewGuid().ToString("N"))
windows\target\debug\roadtoads.exe --screenshot 120 --screenshot-interval 30 --screenshot-dir $outputDir --screenshot-framebuffer -c "goto water"
```

- `--screenshot <ticks>` runs that many ticks then exits, capturing the last; `--screenshot-interval <n>` also every
  n. Output: `frame_<tick>.png` (the window) and, with `--screenshot-framebuffer`, `framebuffer_<tick>.png`.
- Commands after `-c` (one per argument, `-c` last) run before the first tick: `goto <scene> [<mark>[+N]]` to start
  at a scene or a moment in it, `play <scene>` to play its inputs, `start_round 2`, `skip_title`.

Don't change rendering, settings or save data just to capture an image. Don't commit captures unless asked.
