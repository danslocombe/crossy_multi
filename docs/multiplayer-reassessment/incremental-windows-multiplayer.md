# Incrementally adding multiplayer to the Windows game

This is a proposed development plan, not a description of implemented features.
It builds on the [source review](README.md) and the
[prediction discussion](prediction-and-game-feel.md).

## Goal

The original multiplayer was abandoned because synchronization and input
propagation did not reliably work, not merely because correct rollback produced
unpleasant visual corrections.

The next attempt should make those correctness failures easy to isolate and
reproduce. Keep the existing game feel, but establish correctness incrementally
instead of debugging the simulation, protocol, clocks, and presentation together.

There are concrete defects in the old implementation, including player-identity
allocation. The investigation did not establish which defects caused every
historical failure. This plan does not depend on finding one definitive
explanation for those old sessions.

## Architecture

Introduce a small headless session layer between input collection, simulation,
and Windows presentation:

```text
Keyboard/controllers
        |
Recorded per-frame input
        |
Session driver: local / rollback-test / network
        |
Game simulation
        |
Windows presentation
```

Use the same simulation adapter in every mode. It needs three operations:

```text
Save state
Restore state
Advance exactly one frame with supplied inputs
```

The headless layer should depend on `core`, not on Raylib or the Windows
executable. Networking should not require rewriting the movement or pushing
logic.

## Milestone 1: Create the boundary, keeping the game local

The current Windows input controller samples devices, buffers commands, creates
players, and modifies the timeline. `Client::tick` then advances simulation and
updates presentation.

Separate these responsibilities without introducing remote players yet.

Move gameplay-affecting bookkeeping, such as buffered directions, into saved
state while preserving its current behaviour. Define exactly which simulation
state a frame number identifies and which input advances it.

Hardware is sampled once and recorded. Replaying a simulation frame must never
poll controllers again, consume a fresh keypress, or ask an AI to make a new
decision. Replay uses the already-recorded inputs.

Player identity and the initial roster can be fixed at setup for the first
prototype. Cosmetics and device mappings need not all become rollback state,
but gameplay outcomes must not depend on unsaved presentation state.

**Acceptance:** the same recorded controls produce the same gameplay as before
the refactor. The game remains entirely local.

Relevant integration points:
`windows\src\player_local.rs:74-184`,
`windows\src\client.rs:172-238`.

## Milestone 2: Prove save/restore/replay without graphics or networking

Create a headless runner that accepts:

- A map seed and game configuration.
- An initial state and player roster.
- A frame-by-frame input recording.

Run the recording normally, then restore earlier snapshots and replay sections.
For example:

```text
Run frames 0-300 normally.
Restore frame 120.
Replay the original inputs through frame 300.
Compare every resulting simulation frame with the original run.
```

Compare complete gameplay state, not merely frog positions. Include movement
timers, rules, alive states, round counters, and input buffers. Use independently
constructed maps as well, so sharing a cache does not conceal a dependency.

Start with small movement and pushing scenarios. Expand to river movement, ice,
deaths, and round transitions.

**Acceptance:** identical gameplay state after replay. On failure, report the
first differing frame and field.

At this stage, a failure cannot be caused by packet delivery, clock
synchronization, or rendering. It belongs to simulation or the save/restore
boundary.

## Milestone 3: Play the Windows game with forced rollback

Add a developer mode that performs unnecessary rollbacks during ordinary local
play:

```text
Advance.
Save.
Rewind several frames.
Replay identical inputs.
Render only the final result.
```

GGRS provides `SyncTestSession` for this purpose. It operates without networking,
forces rollback/resimulation, and compares saved checksums. Configure a useful
check distance within the library's allowed prediction window.

This catches integration mistakes that headless tests miss. In particular, replay
must not call the entire current `Client::tick`, thereby playing sounds, spawning
effects, or consuming controls repeatedly.

The game may advance several simulation frames during a replay, but presentation
should update from the resulting state rather than repeat every discarded
intermediate presentation update.

**Acceptance:** the Windows game is playable with forced rollback enabled, with
identical simulation results and no visible or audible difference caused by
replaying identical input.

This is the first major deliverable: the actual game continuously exercising
rollback, with networking and unknown remote input excluded.

## Milestone 4: Run two peers in one process through a fake network

Introduce missing and delayed remote input, but still use no real sockets.

Run three independent worlds:

- Peer A, receiving A's input immediately.
- Peer B, receiving B's input immediately.
- A reference simulation, receiving both players' recorded input on time.

Connect A and B through scheduled message queues. Start with fixed delay, then
add jitter, packet loss, duplication, reordering, and temporary stalls.

If using GGRS, implement its `NonBlockingSocket` interface with in-memory queues.
That lets the test exercise the actual session protocol rather than a separate
approximation of it.

The central assertion is:

> For a frame whose inputs are confirmed on both peers, both gameplay states
> must match each other and the reference simulation.

Do not compare current predicted states and call every difference a desync.
Conversely, do not merely wait for a later snapshot correction and declare the
protocol correct.

Capture the initial state, input recording, delivery history, and first mismatch
when a failure occurs. Preserve enough information to replay the simulation
failure deterministically. Turn failing cases into permanent regression tests.

Use scenarios that force interaction: simultaneous moves, pushes interrupted by
other moves, dodges, and death reversals. Unobstructed movement alone is not
enough.

**Acceptance:** within the supported delay window, confirmed states agree.
Outside that window, the session follows an explicit stall/disconnect policy
rather than silently losing commands.

## Milestone 5: Connect two actual Windows processes

Replace the fake transport with localhost sockets. Keep the same simulation
adapter, session driver, and diagnostics.

Deliberately restrict the first real-network prototype:

- Two players with identities assigned before simulation starts.
- A fixed roster.
- An agreed seed, configuration, and initial state.
- No matchmaking, reconnect, spectators, or joining halfway through a match.

Run two windows on one machine, then two machines on a LAN.

Add a small diagnostic overlay showing the current frame, confirmed frame,
rollback depth, and desync status. GGRS also supports peer checksum-based desync
detection.

**Acceptance:** the real transport produces the same correct results as the fake
transport. Any disagreement produces a useful capture, not merely a visual
glitch and a wall of logs.

## Milestone 6: Add lifecycle features individually

Add lobby participation, leaving, disconnection, rematches, reconnecting, and
eventually Internet matchmaking one at a time.

For each feature, first add a scenario in the headless/fake-network runner that
exercises it under delay. Then expose it in the playable client.

Joins become explicit simulation events rather than arbitrary local mutations.
Online pause needs a policy other than pausing one machine's simulation while
the other machine continues.

The earlier stages remain available to distinguish a new lifecycle problem from
a regression in simulation or ordinary input exchange.

**Acceptance:** each added feature has a defined, reproducible outcome under
normal delivery and the supported failure conditions.

## Reuse the simulation; consider replacing the synchronization protocol

The default recommendation is a GGRS-based two-player prototype using the current
game simulation, rather than resurrecting the old browser/server protocol.

This deliberately starts with peer-to-peer rollback. It is a change from the
previous server-authoritative architecture, not a drop-in transport replacement.
If server authority is required, the same incremental testing structure still
applies, but the session implementation and confirmation policies will differ.

GGRS requests save, load, and advance operations from the game. Its
`PredictDefault` strategy is intended for sporadic one-shot inputs and can
represent "predict no new hop" rather than repeatedly predicting the last
direction.

A library reduces the synchronization machinery owned by the game. It does not
establish that the game's snapshots are complete, that replay is deterministic,
or that lifecycle and presentation are correct. Those remain the purpose of the
milestones above.

Do not introduce input delay or change pushing semantics merely to make the
prototype easier. Begin with the current local feel as the baseline.

## First deliverable

Aim first for:

> The Windows game running in forced-rollback mode, offline, with reproducible
> input recordings and precise mismatch reports.

That establishes a concrete foundation before another packet crosses a network.

## References

The library capabilities below were consulted in the GGRS 0.13.0 API
documentation. Check compatibility when choosing the project's dependency
version.

- Save/load/advance requests:
  `https://docs.rs/ggrs/0.13.0/ggrs/enum.GgrsRequest.html`
- Offline forced-rollback session:
  `https://docs.rs/ggrs/0.13.0/ggrs/struct.SyncTestSession.html`
- Custom transport interface:
  `https://docs.rs/ggrs/0.13.0/ggrs/trait.NonBlockingSocket.html`
- Session configuration and desync detection:
  `https://docs.rs/ggrs/0.13.0/ggrs/struct.SessionBuilder.html`
- Neutral prediction for one-shot inputs:
  `https://docs.rs/ggrs/0.13.0/ggrs/trait.InputPredictor.html`
