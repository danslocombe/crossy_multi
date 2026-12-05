# Headless gameplay replay

This implements the recording/playback foundation of the replay-first multiplayer plan. It
records **simulation commands and gameplay state**, not video or raw keypresses.
It has no Raylib, Windows-client, WASM, or networking dependency.

Implemented:

- A versioned JSON recording containing the exact map seed, initial state, every
  frame's commands and expected state, and an explicit end record.
- Recording of existing core ticks, with detection of between-tick state/seed
  mutations.
- Linear headless playback through `GameState::simulate`.
- Snapshot save/restore and replay using independently reconstructed maps.
- First-divergent-frame and field diagnostics.
- A scripted pushing fixture and regression coverage for replay, restoration,
  drowning, round transitions, malformed files, and the CLI.
- Live Windows capture controls using the same headless-tested `LiveRecording`
  lifecycle and existing simulation tick.
- Automatic capture stops on unsupported external mutations, retention of the
  captured prefix, and retryable saves that never overwrite existing files.

Not implemented yet: Windows forced-rollback presentation, remote players, or
networking. A representative interactive Windows capture is still needed as a
regression fixture. The `demo` command records a scripted core simulation, not a
running Windows game.

## Run

From the repository root:

```powershell
cargo run --manifest-path replay\Cargo.toml --locked -- verify replay\tests\fixtures\pushing.replay.json
cargo run --manifest-path replay\Cargo.toml --locked -- verify replay\tests\fixtures\pushing.replay.json --from-frame 3
```

Create a separate example capture:

```powershell
cargo run --manifest-path replay\Cargo.toml --locked -- demo example.replay.json
```

The destination must not already exist. Captures are never silently overwritten.
The `verify --from-frame` command verifies the entire recording first, then
restores that checkpoint and verifies its suffix. It cannot skip an earlier
failure by starting from a later saved state.

Run the headless suite:

```powershell
cargo test --manifest-path replay\Cargo.toml --locked
```

## Record live Windows gameplay

Run the native client from `windows\` so it can find its existing resources.
For development without Steam:

```powershell
Set-Location windows
cargo run --locked --no-default-features -- --debug
```

Leave the title screen and join every intended player before recording. Open
the developer console with the backtick key. These commands are separate from
the existing GIF `start_recording` / `stop_recording` controls:

| Command | Effect |
|---|---|
| `replay start` | Capture the current gameplay state, map seed, and subsequent ticks. |
| `replay status` | Show capture state, frame count/range, and whether it is unsaved. |
| `replay stop` | Stop capturing; keep the recorded segment in memory. |
| `replay save sample.replay.json` | Save a stopped capture to a new file. |
| `replay discard` | Explicitly discard a stopped in-memory capture, not saved files. |

Close the console to play, then reopen it to stop and save. Paths are relative to
the game's working directory; absolute paths and quoted paths containing spaces
are supported. The parent directory must already exist.

From the repository root, play back the saved Windows recording:

```powershell
cargo run --manifest-path replay\Cargo.toml --locked -- verify windows\sample.replay.json
```

Use `verify ... --from-frame <frame>` with a frame inside the range reported by
`replay status` to also restore a checkpoint and replay its suffix. Live recordings
usually start at a nonzero frame, not frame 0.

New joins (including rejoining after a lobby death), manual new/lobby/restart
commands, and gameplay console edits stop an active capture with a console
error. The preceding captured segment remains available to save. Gameplay itself
continues normally. Checks also run while paused, so console edits do not wait
for another simulation tick to be detected. Normal simulation-driven deaths and
round transitions do not stop capture; pausing alone adds no frames.

An unsaved capture cannot be replaced by another `replay start`. Stop and save
or explicitly discard it first. Failed saves retain the recording so a different
path can be tried. Captures are held in memory until saved; exiting does not
automatically save them, and full-state debug recordings should be kept short.

## Frame convention

State `S_f` is the state **after** frame `f`. Commands `I_f` transform `S_(f-1)`
into `S_f`. Restoring frame 3 means the next playback step applies frame 4's
commands.

Recordings may start at a nonzero frame and retain their original simulation
time. No-command frames are still present. A missing player entry in
`PlayerInputs` has the core's existing `Input::None` meaning.

Input buffering stays outside this adapter. Record the resulting `PlayerInputs`
passed to the core and replay those exact commands; do not poll controllers or
re-evaluate buffering during replay.

## Recording existing simulation ticks

The library exposes `Recorder`, `Snapshot`, `Simulation`, `Replay`, and
`Playback`. `Recorder` observes a before/after pair from the existing simulation;
it does not generate the expected result using the replayer.

```rust
use crossy_multi_core::{timeline::{Timeline, TICK_INTERVAL_US}, PlayerInputs};
use roadtoads_replay::{Recorder, ReplayError, Snapshot};

fn main() -> Result<(), ReplayError> {
    let mut timeline = Timeline::from_seed(Default::default(), "example");
    // Admit the intended fixed roster before starting the recording.
    let mut recorder = Recorder::new(
        Snapshot::capture(timeline.top_state(), &timeline.map)
    )?;

    let commands = PlayerInputs::new();
    let before = Snapshot::capture(timeline.top_state(), &timeline.map);
    timeline.tick(Some(commands.clone()), TICK_INTERVAL_US);
    let after = Snapshot::capture(timeline.top_state(), &timeline.map);
    recorder.record(&before, commands, &after)?;

    let replay = recorder.finish();
    replay.verify()?;
    Ok(())
}
```

An external join, reset, configuration edit, or seed change between recorded
ticks produces an error. A death or round transition performed by the simulation
itself is valid. `LiveRecording` wraps this recorder for the native client:
`tick` advances its existing timeline exactly once, stops capture on error, and
returns that error to the console without changing gameplay or losing the
preceding captured segment. `check_current` detects between-tick edits even when
the game is paused.

`Simulation` and `Playback` load the complete `GameState`, including its
`player_inputs`. They reconstruct maps with `Map::exact_seed`, not `Map::new`,
which would hash the seed again. They do not reuse the old timeline's
membership-repair or input-propagation paths.

## Format and diagnostics

Format version 1 deliberately keeps the full expected state at every frame.
These states also serve as checkpoints. This is more verbose than the eventual
compact-checkpoint/checksum plan, but makes a first-frame, first-field comparison
possible without hiding the expected values behind a hash.

The loader validates versions, fixed timestep, contiguous frames, state times,
recorded inputs, and the end record. Parsing validates structure; `verify()`
executes the actual simulation. This is a developer recording format, not a
sandbox for arbitrary hostile gameplay states.

A mismatch is reported in this form:

```text
frame 5: replay diverged at $.player_states.inner[1].pos.Coord.x: expected 12, actual 8
```

Gameplay states are compared through their serialized fields rather than raw
Rust memory. Non-finite state values that cannot round-trip through JSON are
rejected.

`SIMULATION_VERSION` in `src\lib.rs` is an explicit compatibility tag, initially
`roadtoads-core-4505eed-v1`. It is not an automatic source or dependency
fingerprint. Bump it when gameplay semantics, serialized state, or dependencies
change in a way that affects playback. Keep the lockfile with the runner.

`Playback::restore` loads a recorded checkpoint and verifies subsequent frames.
Library callers should verify the full recording before trusting those
checkpoints; the CLI already does so.

## Next slice

Capture representative real Windows play containing movement and pushing, verify
it headlessly, and preserve a small regression fixture. Then add offline forced
rollback before presentation, replaying only gameplay and never duplicating
sounds, particles, or input polling. Simulated remote peers remain the next
stage after those acceptance criteria are met.
