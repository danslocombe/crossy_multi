---
name: screenshot
description: Capture and inspect Road Toads screenshots for visual iteration on rendering, shaders, effects and gameplay states. Use when asked for screenshots, visual comparisons, or a frame sequence.
---

# Road Toads screenshots

Use the game's built-in capture, not a desktop screenshot. It captures the rendered game including the screen shader, then exits automatically. Capture runs are always windowed (1000x800) and muted.

For repeatable before/after checks of known cases (river splashes, the lobby raft, log crossings), prefer the scene harness: `python windows/tests/visual/shots.py run --tag before`, make the change, `run --tag after`, then `compare before after`. It plays scripted test-mode runs (framebuffer only, no screen shader). See `shots.py list`.

## Capture

1. Read `AGENTS.md`. Run from the repository root.
2. Build the current source first so captures don't come from a stale exe: `cargo build --manifest-path windows\Cargo.toml --no-default-features`. Don't launch another copy if a running game would block the rebuild; report that instead of killing the user's game.
3. Use a fresh output directory under `tmp\screenshots\`.

```powershell
$outputDir = Join-Path $PWD.Path ("tmp\screenshots\" + [guid]::NewGuid().ToString("N"))
windows\target\debug\roadtoads.exe --seed shot1 --screenshot 120 --screenshot-interval 30 --screenshot-dir $outputDir --screenshot-framebuffer -c "start_round 2"
```

- `--screenshot <frames>` runs that many frames then exits, capturing the last one; `--screenshot-interval <n>` also captures every n frames. Always pass a positive frame count.
- Output: `frame_000030.png` (the window, after the screen shader) and, with `--screenshot-framebuffer`, `framebuffer_000030.png` (the raw 160x160 game framebuffer, before the screen shader). Use the framebuffer images to judge pixel art, reflections and anything drawn in the game; use the frame images to judge the CRT/screen shader.
- Always pass `--seed`: without it the map is random each launch.
- Console commands run before the first frame: everything after `-c` is one command per argument, so put `-c` last.
  - `-c "start_round 2"` — skip the title, lobby and countdown and start a round with 2 players (arrows and wasd). Frame 1 is the first frame of the round. Up to 6 players (then pad0..pad3).
  - `-c skip_title` — start in the lobby.
  - No `-c` — the title screen.
- Allow for compilation and startup. If the command keeps running in the background, keep its process ID and read its completion rather than launching it again.

## Driving players

Script presses with `--input-file <path>`. One per line, frames count main loop frames from 1 (the same numbering as the screenshot names):

```
# arrows player hops up every 8 frames, 12 times, starting at frame 10
repeat arrows up 10 8 12
press wasd left 20
```

- `press <device> <dir> <frame>`, `repeat <device> <dir> <first_frame> <every> <count>`; devices `arrows`, `wasd`, `pad0`..`pad3`; dirs `up`, `down`, `left`, `right`.
- With `start_round`, players are bound to devices in the order arrows, wasd, pad0, pad1, ...
- Presses go through the normal input path, so a press on an unbound device during the lobby joins a new player.
- A player can only hop every few frames. A press during the move cooldown is buffered in a single slot (a later press replaces it) and applied when the player can move. Space presses 8+ frames apart for one hop each.
- Put scripts in `tmp\` next to the output, not in the repo.

The same seed, input file, commands and frame numbers give pixel-identical captures, so before/after comparisons are reliable.

## Inspect and compare

1. Check the exit status and confirm the expected PNGs exist in the fresh directory. If capture fails, report the error; do not substitute old screenshots.
2. Open the images with the available image-viewing tool.
3. For before/after comparisons, keep the seed, inputs, commands, frame numbers and flags identical, and save each run to its own directory. `cmp` on two framebuffer PNGs is a quick check that nothing changed.
4. Report the image paths and concrete visual observations. A still shows appearance; use a denser sequence when judging motion.

Don't change rendering, settings or save data just to capture an image. Don't commit captures unless asked.

The flags live in `windows\src\launch_args.rs`, the capture in `capture_frame` in `windows\src\main.rs`, scripted input in `windows\src\scripted_input.rs`.
