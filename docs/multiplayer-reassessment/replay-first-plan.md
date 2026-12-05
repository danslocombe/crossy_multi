# Replay-first multiplayer implementation plan

Date: September 7, 2026

Planning branch: `multiplayer-replay-plan`

This is an implementation plan, not a description of completed features. It
refines the earlier [incremental plan](incremental-windows-multiplayer.md) into
the three stages agreed in discussion:

1. Record gameplay, play it back, and exercise snapshot restoration.
2. Run independent peers with simulated remote-input delivery and network faults.
3. Replace simulated delivery with actual networking.

The purpose is to isolate correctness failures before evaluating online game
feel. The earlier [source review](README.md) distinguishes known implementation
defects from legitimate prediction corrections.

## Implementation status

The first headless slice is implemented in `replay\`: a recorder API, versioned
JSON format, exact-state playback and restoration, a CLI, and regression
fixtures. Its package README documents usage and limitations.

For this initial debug format, every frame stores its full expected gameplay
state rather than only a checksum. This enables precise first-field diagnostics
and makes every recorded frame a checkpoint. Compact storage can follow later.

The Windows recording slice is also implemented: `replay start`, `replay stop`,
`replay save <path>`, `replay status`, and `replay discard` are available in the
developer console. `replay\src\recording.rs` owns the headless-testable capture
lifecycle. `windows\src\client.rs` passes the existing post-buffering inputs
through its tick adapter exactly once, before ordinary presentation.

Unsupported external state/seed mutations stop recording and retain the captured
prefix. Console edits are checked even while paused, and manual resets explicitly
end the segment. Failed saves retain the capture for retry; existing files and
unsaved in-memory captures are not silently overwritten. GIF recording controls
are unchanged. No gameplay or input-buffer refactor was made.

The native non-Steam build and headless capture lifecycle are covered, but a
representative interactive Windows movement/pushing recording has not yet been
captured as a regression fixture. Windows forced-rollback presentation and
Stages 2-3 are not implemented. The next work is to capture and verify that
live segment, then implement Stage 1F, not start networking prematurely.

## Constraints and starting point

The simulation/presentation separation largely already exists:

- `core\src\game.rs` owns cloneable, serializable gameplay state and its
  `GameState::simulate` transition.
- `core\src\timeline.rs` advances the same simulation and retains frame history.
- `windows\src\client.rs:172-238` assembles inputs, advances the timeline, then
  updates presentation from the result.
- Camera, interpolated positions, animation, audio, and particles remain in the
  Windows client.

Do not begin with a broad architectural refactor. The first stage is an adapter
and replay-harness task around this existing boundary.

Preserve the current movement, pushing, and input-buffering behaviour. Do not add
input delay or change hop timing merely to make the prototype easier.

Use a fixed initial roster for the first implementation. Matchmaking, reconnect,
spectators, browser support, and mid-session player admission are out of scope
until the basic system is reliable.

## Input and frame contracts

### Record commands, not device events

Initially record the final `PlayerInputs` supplied to a simulation tick, after
the existing local input-buffering logic has selected them.

This preserves the current input contract. Playback does not poll a keyboard,
read a controller, run an AI, or re-evaluate whether a buffered direction should
have been issued.

The input buffer does not need to move into `GameState` for command playback.
Recording raw button presses and replaying the buffer itself would be a separate
design change, not a prerequisite.

### Match the core's frame convention

Use one explicit convention throughout the recorder and replay adapter:

```text
S_f = gameplay state after frame f
I_f = commands applied to advance S_(f-1) into S_f

S_f = simulate(S_(f-1), I_f, TICK_INTERVAL_US, map)
```

This matches the core incrementing its frame ID and recording the supplied
commands in the resulting state.

Correcting input for frame f requires a snapshot at f-1 or earlier. Never accept
a correction merely because state f is retained if the required predecessor is
unavailable.

When integrating a session library, explicitly map its before/after-frame
convention onto this one rather than assuming the frame numbers match.

### Separate three kinds of state

| Kind | Purpose |
|---|---|
| Gameplay snapshot | Restore simulation precisely: players, movement, rules, frame/time, and other gameplay-affecting data. |
| Immutable command history | Replay the exact commands already assigned to each frame. |
| Presentation state | Animate and display the final simulation result; do not execute it for every intermediate replay frame. |

For the first stage, a gameplay snapshot includes the complete `GameState` and
the exact map seed needed to reconstruct its map. Configuration and round/game
identifiers already contained in `RulesState` must be preserved.

Keep the complete state when restoring it, including its recorded `player_inputs`.
Do not accidentally omit fields by rebuilding a snapshot through a convenience
constructor intended for a different purpose.

## Stage 1: Recording, playback, and forced rollback

### 1A. Add a small headless replay library and runner

Proposed location: a new `replay\` crate depending on `core`, with a library for
the format and playback adapter and a small command-line runner.

The Windows client may depend on that library for recording. The replay crate
must not depend on the Windows executable or Raylib.

Proposed responsibilities:

- Versioned replay-file serialization and loading.
- Exact initial-state and map reconstruction.
- Advancing the existing core simulation with recorded commands.
- Snapshot capture, restore, and replay.
- State comparison and useful failure reports.

Do not create a second implementation of movement, pushing, or rules.

### 1B. Define a versioned recording format

Use a straightforward JSON format for the first implementation.

| Record | Contents |
|---|---|
| Header | Format version, simulation build/revision identifier, fixed timestep, exact map seed, initial `GameState`. |
| Frame | Resulting frame ID, complete `PlayerInputs`, expected gameplay-state checksum. |
| Checkpoint | Frame ID and complete gameplay snapshot at a configurable interval. |
| End | Final frame and expected final gameplay state. |

Store no-command frames explicitly so gaps cannot be confused with intentional
neutral input. An omitted player entry within `PlayerInputs` may retain its
existing `Input::None` meaning, but that convention must be documented.

Preserve the original frame IDs and simulation time if recording begins partway
through a session.

Checksums must cover a stable serialized representation, not raw Rust struct
memory, pointers, or padding. Checksum mismatches should lead to a field-level
comparison, not merely an opaque "desync" message.

Reject unsupported formats, incompatible simulation versions, truncated files,
and invalid frame sequences with actionable errors. Surface recording/write
failures through the existing Windows console/error-reporting conventions.

### 1C. Capture live Windows gameplay at the existing boundary

Add developer controls to start, stop, and save a recording.

Capture the initial gameplay state after the intended players have been admitted.
For each subsequent simulation tick:

1. Obtain the existing locally assembled `PlayerInputs`.
2. Advance the normal simulation exactly once.
3. Record those commands and the resulting gameplay checksum.
4. Continue normal presentation.

The following distinction is essential:

- A death or round transition produced by the core simulation is part of the
  recording and should replay normally.
- A new local player, console state edit, manual seed reset, or other external
  mutation is not yet represented by the command stream.

Detect unsupported external mutations and stop the recording with an explanation,
or explicitly start a new recording segment. Do not silently create a replay
that cannot reconstruct what happened.

In particular, current player creation selects a spawn using `PlayerLocal`
positions and modifies the timeline outside its ordinary simulation tick.
Dynamic admission should not slip into the fixed-roster recording path unnoticed.

### 1D. Establish linear playback

Load the recording and replay it headlessly from its initial state. Compare the
result of every frame with the checksum captured during actual Windows play.

Reconstruct the map from the stored exact seed. Do not hash an already-realized
seed again through `Map::new`.

Repeat with independently constructed map instances. Sharing one `Arc`-backed
map cache between runs could conceal an unwanted dependency.

On failure, report:

- The first divergent frame.
- The commands applied on that frame.
- Expected and actual gameplay fields.
- The recording and checkpoint needed to reproduce the failure.

### 1E. Exercise snapshot restoration

After linear playback works, restore snapshots and replay forward:

```text
Replay frames through 300 normally.
Restore S_120.
Replay I_121 through I_300.
Compare every resulting state with the original run.
```

Cover different restore distances and points near movement completion, pushes,
deaths, and round boundaries. Include short histories and oldest-retained-frame
boundaries explicitly.

Start with synthetic recordings for small scenarios, then preserve representative
recordings from the real Windows game as regression fixtures.

### 1F. Add offline forced rollback to the Windows client

In a developer mode, repeatedly restore a recent snapshot and replay the same
known commands before presentation.

The replay path must execute only gameplay simulation. It must not call the
entire Windows `Client::tick`, poll input again, or repeat sounds, particles,
controller vibration, and other presentation effects.

This can use a small explicit replay driver initially. If the session-library
adapter is introduced here, GGRS's offline `SyncTestSession` is another way to
exercise this boundary. Neither option should change the simulation itself.

### Stage 1 acceptance criteria

- A live Windows recording reproduces its gameplay state headlessly.
- Restoring and replaying produces identical gameplay state at every compared
  frame, not merely the same final position.
- Independent map instances produce the same result.
- Recorded commands retain the existing local control semantics.
- Unsupported external state mutations are reported rather than ignored.
- Forced rollback with identical commands causes no visible or audible change.
- Failures identify the first divergent frame and are reproducible from a file.

Do not proceed to remote prediction while these criteria are failing.

## Stage 2: Independent peers and simulated delivery

### 2A. Choose the actual session driver

The default recommendation is a fixed-roster, two-player GGRS integration,
preserving the game's shared core simulation.

This is deliberately a peer-to-peer prototype, not a restoration of the old
server-authoritative LKG protocol. If retaining server authority becomes a
requirement, make that decision before implementing this stage; the testing
structure remains useful, but the protocol and confirmation rules differ.

Keep the Stage 1 replay format independent of the session library.

Use neutral/default prediction for missing one-shot commands. GGRS's
`PredictDefault` is the intended candidate, rather than repeating the last
nonempty direction. Add an explicit case proving that a missing remote command
does not initiate repeated hops.

Let existing movement continue through the simulation normally. Predicting no
new command must not freeze a frog already moving.

Start with zero added input delay. Configure and document a bounded prediction
window and an explicit stall/disconnect outcome when the supported window is
exceeded.

Do not assume the old prototype's proposed one-second input-expiry policy is
automatically the session library's policy. Any decision to finalize missing
commands as neutral must be consistent across participating simulations.

### 2B. Run two peers and an oracle

Run three independent simulation instances:

```text
Recorded A commands ----> Peer A
Recorded B commands ----> Peer B

Peer A <---- simulated transport ----> Peer B

Recorded A + B commands, on time ----> Reference simulation
```

Each peer immediately knows its own commands and predicts missing remote
commands. The reference simulation has the complete recorded input stream.

Keep player identities, the initial roster, map seed, configuration, and starting
state explicit and identical. Device ownership is local metadata, not a source of
peer-dependent player IDs.

### 2C. Exercise the real protocol through an in-memory transport

Use the chosen session driver's actual send/receive path. With GGRS, an
in-memory implementation of `NonBlockingSocket` is the proposed seam.

The scheduler changes packet delivery, not the frame IDs or contents of gameplay
commands.

Add fault cases incrementally:

| Case | What it isolates |
|---|---|
| No delay | Basic session integration and frame conventions. |
| Fixed symmetric delay | Ordinary prediction and late-input replay. |
| Asymmetric delay | Different peer prediction depths. |
| Seeded jitter | Varying arrival times. |
| Reordering and duplication | Ordering and duplicate handling. |
| Packet loss | Recovery/retransmission within the supported window. |
| Brief simulation or delivery stalls | Catch-up and prediction-window behaviour. |
| Outages beyond the supported window | Explicit failure policy instead of silent divergence. |

Control simulation advancement separately from packet delivery. Where library
timers depend on wall time, account for that explicitly rather than assuming a
random seed reproduces all timing. Capture the actual input-arrival history so
the resulting simulation failure can be replayed independently of live timers.

### 2D. Compare the right states

For each frame f confirmed on both peers:

```text
PeerA(S_f) == PeerB(S_f) == Reference(S_f)
```

Compare full gameplay state.

Different current predicted states are expected and are not, by themselves, a
desync. Conversely, a later corrective snapshot must not conceal a failure to
agree on already-confirmed history.

When intentionally exercising disconnection or another exceptional policy, the
reference scenario must include the same agreed policy event. Do not compare a
session that has removed a player with an oracle that continues applying that
player's commands forever.

### 2E. Capture failures and inspect presentation

Every failure capture should include:

- Initial state, seed, configuration, and simulation version.
- Per-player commands with their simulation frame IDs.
- Packet delivery and input-arrival history.
- Peer advancement and confirmation progress.
- Snapshot/checksum information around the first disagreement.
- The configured prediction and failure policies.

First establish confirmed-state correctness. Then render the peers using the
Windows presentation path, or replay their captured predicted-state histories,
to inspect how real corrections appear.

Include simultaneous moves, interrupted pushes, dodges, death reversals, river
movement, and round transitions. Open-space movement alone is insufficient.

### Stage 2 acceptance criteria

- Confirmed gameplay states agree with each other and the reference simulation.
- The agreed one-shot input prediction behaves as intended.
- Supported faults recover without losing or applying commands twice.
- Unsupported conditions produce the documented stall/disconnect result.
- Failures produce useful, reproducible captures.
- Rendering exposes prediction corrections without being mistaken for proof of
  simulation disagreement.

This stage already owns real prediction, rollback, input handling, and protocol
behaviour. Stage 3 must not introduce a second multiplayer implementation.

## Stage 3: Actual networking

### 3A. Substitute the transport

Replace the in-memory transport with the selected native socket implementation.
For the proposed GGRS prototype, start with native UDP on explicit local
addresses.

Keep the same simulation adapter, session driver, player/frame conventions,
checksums, and failure captures.

Start with two processes on one machine. Use developer startup configuration for
the two fixed player identities and an agreed initial state. Do not add discovery
or matchmaking yet.

Ensure both processes agree on format/protocol version, simulation build, seed,
configuration, and roster before advancing the match.

### 3B. Move through increasingly realistic environments

1. Two Windows processes on localhost.
2. Two Windows machines on a LAN.
3. Internet connections, after choosing the necessary connection-establishment
   and traversal/relay solution.

Reuse the Stage 2 delivery-fault shim where possible, so known scenarios remain
available with actual sockets.

Network progress and simulation pacing must not accidentally depend on one
window drawing at exactly 60 FPS. Define behaviour for a minimized, stalled, or
paused client rather than silently stopping just one peer's game.

### 3C. Keep diagnostics small and actionable

Display a developer overlay containing:

- Current simulation frame.
- Confirmed frame.
- Rollback depth.
- Peer input age or progress.
- Desync/failure status.

On disagreement, save the same structured capture used in Stage 2. Do not rely
only on verbose console output or on observing a visual glitch.

### Stage 3 acceptance criteria

- Real transport preserves the correctness established with in-memory delivery.
- Localhost and LAN matches complete repeated movement, pushing, deaths, and
  round transitions without confirmed-state disagreement.
- Supported interruptions recover; unsupported interruptions fail explicitly.
- Every detected disagreement has a useful capture.
- Internet-play limitations are distinguished from simulation correctness.

## Features to add only after the three stages

Add dynamic joining, leaving, reconnecting, spectators, coordinated pause,
rematches with external configuration changes, and matchmaking one at a time.

Each feature first gets a headless or fake-network scenario. Gameplay-affecting
lifecycle changes must be represented by explicit, agreed events rather than
inferred from differences between predicted snapshots.

The current native join/spawn path and the old timeline's membership-repair
logic are not ready-made network lifecycle implementations.

## Suggested implementation slices

These are proposed reviewable changes, not existing files or commands.

| Slice | Deliverable | Dependency |
|---|---|---|
| 1 | Headless replay crate, format, frame convention, and small synthetic fixtures. | Existing core simulation. |
| 2 | Windows recording controls, checkpoints, and mutation guards. | Slice 1. |
| 3 | Recorded-playback comparisons, snapshot restoration, and regression fixtures. | Slices 1-2. |
| 4 | Playable offline forced-rollback mode. | Slice 3. |
| 5 | Two-peer session adapter, neutral prediction, and in-memory transport. | Slice 4. |
| 6 | Fault schedules, confirmed-state oracle, and failure captures. | Slice 5. |
| 7 | Real localhost transport and minimal diagnostics. | Slice 6. |
| 8 | LAN/Internet operation and explicit connection-failure handling. | Slice 7. |

Use Rust's existing test tooling and the current core simulation. Do not require
a graphics build to run the headless regression suite.

## First concrete target

Record a short, fixed-roster Windows session containing movement and pushing.
Replay it headlessly with matching per-frame gameplay state. Restore an earlier
checkpoint and replay it again with the same result.

That is the first implementation target. No new networking, wholesale state
refactor, or change to game feel is necessary to reach it.
