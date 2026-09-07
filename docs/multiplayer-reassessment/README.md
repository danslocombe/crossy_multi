# Multiplayer reassessment

This is a fresh review of the online game and its relationship to the current
local game. It deliberately does not replace or edit `docs\multiplayer`.

The source baseline is commit `4505eed` ("Fix windows build", January 2, 2026).
Line references below refer to that version. The investigation included source
and history inspection, build attempts, isolated native simulation probes, and
execution of the shared core as WebAssembly. It did not restore a playable online
build or establish the cause of every historical bad session.

The follow-up discussion is recorded in [Prediction and game feel](prediction-and-game-feel.md).
That document clarifies the intended prediction model and why the prototype's
100-frame recovery baseline is not itself an architectural mistake.

## Overall assessment

Keep full-world prediction and rollback as a serious candidate. The shared
simulation is a useful foundation; there is no evidence that predicting no new
remote hop is fundamentally wrong for this game.

Separate three problems:

1. Actual protocol and lifecycle bugs.
2. Presentation treating speculative gameplay as settled fact.
3. Later local-game changes that broke assumptions in the old web version.

The product criterion is game feel, not merely eventual agreement between
machines. Correct networking that makes Road Toads feel worse is not a successful
outcome.

## What the earlier diagnosis gets wrong

The claim that refusing to overwrite non-`None` inputs prevents prediction
correction is misleading for the existing input model.

A recorded input means "this player issued an Up command on frame 200", not
"the simulation successfully moved the player Up". `GameState` retains the
command even if a push, cooldown, or obstacle prevents its execution.

Remote players receive predicted `None` commands. Their real commands fill those
slots and trigger replay. Therefore:

- Preserving original local commands during `rebase` is normally correct.
- A move becoming ineffective when a late push is incorporated is not proof of a
  corrupt input history.
- Allowing provisional server `None` values to overwrite real local commands
  indiscriminately could make reconciliation worse.
- Changing the protocol to reject commands, revise commands, or predict nonempty
  remote commands would require revisiting this first-write-wins assumption.

The isolated delayed-push scenarios converged for both server and client replay
modes with delivery delays from 1 to 24 frames. That supports the basic mechanism;
it is not a proof of correctness for every gameplay state or target platform.

Useful existing properties include cloneable simulation state, stable player
iteration, fixed simulation steps, and hazards computed from seed and simulation
time. A wholesale floating-point rewrite is not justified by the findings.

Sources: `core\src\game.rs:361-391`,
`core\src\timeline.rs:181-275`,
`core\src\map\obstacle_row.rs`.

## Findings relevant to the original online game

### Player identity can collide during joining

`web-server\src\crossy_server.rs:176` assigns a player's ID during `/play` using:

```rust
let client_id = game::PlayerId(inner.clients.len() as u8);
```

The value is the total number of clients at that moment, not a player identity
reserved for the requesting socket. This sequence assigns the same ID twice:

```text
A joins
B joins
A calls /play -> PlayerId(2)
B calls /play -> PlayerId(2)
```

Two clients can consequently predict different commands for the same frog.
Sequential manual joining can conceal the problem. The allocation line dates to
July 13, 2021, so it predates the later rollback rework.

Reserve an identity once, make `/play` idempotent, and model connection/player
lifetime explicitly. Disconnect currently removes timeline membership without
removing the corresponding stored client record. Identity reuse and reconnects
must not cause old input history to address a different incarnation of a player.

Sources: `web-server\src\crossy_server.rs:176-186,325-328,449-454`.

### Latest server state is authoritative but still speculative

The server itself predicts missing input and rolls back. A concrete core scenario
demonstrates the consequence:

```text
Frame 1: the local player dodges a car.
Frame 4: the server, still missing that command, says the player died.
The command arrives.
The server rolls back; the player is alive and the round is active again.
```

The isolated example used a road tile at `(7, 0)` and a frame-1 Up command. After
replay, player and rules state matched the on-time simulation. The provisional
death was not a determinism failure.

The browser mixes temporal sources:

- Player positions come from its predicted timeline.
- Death and round information come from the latest received server rules.
- Some prop randomness uses the LKG round identifier.

The JavaScript creates corpses and death effects from provisional death
information. That creation is not undone when the death disappears; the
`created_corpse` flag resets on a new round. This can produce visibly broken play
even when the underlying simulations eventually agree.

Distinguish predicted state, confirmed outcomes, and presentation. Cosmetic
effects need explicit policies: cancel them, reconcile them, or deliberately let
short effects finish. Irreversible round/score presentation should not accidentally
depend on an outcome that can still change.

`ClientSeenPushManager` is useful prior art, not simply disposable debugging code.
It identifies a push by participants and frame, then tracks whether the push
remains valid.

Sources: `web-client\src\lib.rs:557-645,790`,
`web-client\js\components\player.js:269-314,352-353`,
`web-client\src\client_seen_pushes.rs`.

### LKG is a recovery baseline, not an enforced finality boundary

The server publishes a baseline at `top - 100`, approximately 1.67 seconds behind
the current simulation. It also accepts older commands within retained history.

For example, at top frame 200, accepting command 90 changes state 100. The
command is absent from `inputs_since_frame(100)`, but the revised full baseline
carries its effect in that same server iteration.

This is not inherently unrecoverable. A mutable snapshot is a valid
reconciliation mechanism. The problem is interpreting its name as a guarantee
that its outcomes can never change.

The number 100 is a prototype parameter, not a fundamental defect. It also does
not impose 100 frames of local input delay: ordinary late commands are replayed
when received. A policy that ignores commands after a sufficiently long outage is
reasonable, but the current input-acceptance path does not enforce a cutoff tied
to LKG.

Received-time acknowledgements are not the same as an explicit statement that
every player's commands through a frame are final. Define input completeness or a
deadline policy, including how missing input is finalized and how the affected
client learns of rejection.

Sources: `web-server\src\crossy_server.rs:258-306,330-375,423-439`,
`core\src\timeline.rs:142-177,212-275`.

### The retained-history boundary has a real failure

With top frame 600 and 512 retained states, the oldest retained state is frame 89.
A command for frame 89 can be written into that state's input record, but replay
cannot start because state 88 is absent. The function still returns success and
the command's effect is never simulated.

Commands older than retained history are also skipped while the call returns
success. The server trusts that success; a corrected snapshot cannot repair an
effect the authoritative simulation never applied.

Use explicit acceptance/rejection outcomes and retain the predecessor required
for every frame eligible for correction. Growing the buffer alone is not a fix.

Sources: `core\src\timeline.rs:212-275,392-395`,
`web-server\src\crossy_server.rs:304-306,330-371`.

### Clock synchronization remains in an experimental state

The browser's active `server_start` is assigned only on the first timing
response. Later responses update `server_start_lerping`, but the tick loop uses
the original anchor, not that smoothed value.

Commit `631c12e` on March 15, 2023 introduced the first-response-only assignment.
This may have been deliberate instrumentation; it does not establish that the
underlying timing formulas were fundamentally mistaken. It does mean that a graph
of improving estimates is not evidence of active frame synchronization.

Use a bounded frame-synchronization policy rather than blindly wiring a smoothed
floating-point timestamp into gameplay.

Sources: `web-client\src\lib.rs:186-205,297-347`.

## Regressions from the newer local game

### Lobby drowning conflicts with replay's membership repair

The old replay code copies players from the original history into a newly
simulated state when they are missing. Its intent is to preserve joins.

The raft lobby removes drowned players from simulation membership. Combining
these behaviours gives a concrete divergence:

```text
Start a frog at (3, 13).
Issue Down on frame 1, into the lobby river at y=14.
On-time simulation: the frog disappears.
Deliver the same command at frame 20 and replay: the frog is resurrected.
```

Both client and server replay modes copy the frog back from the old predicted
history. Lobby removal was introduced in `a9363de` on December 30, 2024. This is
therefore a revival obstacle, not an explanation for the original 2021-2023
networking trouble.

Joins and disconnects should be explicit frame-stamped events, rather than
inferred from differences between speculative snapshots.

Sources: `core\src\timeline.rs:310-348`,
`core\src\crossy_ruleset.rs:169-184`.

### Rebase does not preserve joins after its anchor

A timeline with an anchor at frame 10, a join at frame 15, and subsequent input
for that player loses the player when rebased from frame 10. `rebase` replays
inputs, not the join event.

This matters when integrating the current native join flow. It is not by itself
proof that the old browser's normal join sequence exercised this exact case.

Source: `core\src\timeline.rs:181-208`.

### New ice generation traps under browser WASM

`core\src\map\icy.rs:21` calls `std::time::Instant::now()` for generation timing.
Executing the shared core under `wasm32-unknown-unknown` successfully moved a frog
in the lobby, then trapped at that call when generating ice.

Repairing the browser's stale Rust calls would not fix this runtime problem.
Remove or platform-gate the profiling clock; it is not needed to determine the
generated map.

## Build and startup state

| Area | Finding |
|---|---|
| Current server | Compiles with the installed Rust toolchain after restoring missing dependencies. No server process was started during the investigation. |
| Browser tooling | Locked `wasm-bindgen` 0.2.82 is rejected by the installed compiler. |
| Browser source | Compatible WASM dependencies expose six stale core API calls. |
| Browser runtime | Shared-core ice generation traps at `Instant::now()`. |
| Static files | The server default points to an old checkout; a positional directory argument overrides it. |
| Logging | `logs` must exist and be writable relative to the process working directory. `TelemetryTracer::new` opens a file but does not create parent directories. |
| Local networking | The backend binds plain HTTP/WS on all interfaces at port 8080. Enabling Warp's TLS dependency feature does not configure TLS serving. |
| Remote networking | Browser code forces localhost HTTP/WS endpoints, which address the visiting machine rather than the host. |
| Development setup | Webpack has no backend proxy configured. `npm run build` requests development mode despite the README's release wording. |
| Reconnect | Browser socket closure is logged, but there is no reconnect flow. |

The six stale API calls are at `web-client\src\lib.rs:563,753,834`,
`web-client\src\ai\go_up.rs:81`, and
`web-client\src\client_seen_pushes.rs:41-42`.

Other startup sources: `web-server\src\main.rs:103-172`,
`web-server\src\crossy_server.rs:63-66`,
`core\src\telemetry.rs:12-13`,
`web-client\js\index.js:7-40,153-155`,
`web-client\webpack.config.js`, `web-client\package.json`.

## Useful historical baseline

For recovering the old browser experience, use a separate worktree at `c3e8976`
("Cap to 60fps", March 12, 2024).

Its core and server match `66798db` ("Cleanup ai overlay to draw commands",
June 7, 2023); the difference in these game components is the browser's 60-FPS
cap. This avoids mixing historical networking behaviour with the later native
ice and raft changes.

This is a controlled recovery candidate, not a claim that it builds unchanged
with current tooling.

`origin/predictions`, at `2a5f8e4` on June 18, 2023, is unmerged and contains
unfinished player-death/round prediction code, including unresolved names and
empty methods. It is not a completed solution hidden on another branch, but it
does show that prediction/presentation issues were already being explored.

## Proposed recovery sequence

1. Recover a matching historical browser/core/server version with narrow tooling
   and configuration repairs. Serve built assets from the backend on
   localhost:8080. Fix player identity before interpreting multiplayer behaviour.
2. Run multiple timelines with scheduled input delivery, stalls, joins, and
   disconnects. Distinguish confirmed-state disagreement from a valid correction
   that presentation handled badly. Two localhost tabs behaving well do not rule
   out timing-dependent code defects.
3. Define command expiry, confirmation, and lifecycle events. Preserve immutable
   sparse commands where appropriate, but distinguish unknown input from input
   finalized as neutral. Make out-of-window behaviour explicit.
4. Integrate a session layer with the current native game, not the whole browser
   client. Native pause stops simulation; effects and round presentation live
   outside the timeline. Those boundaries need deliberate online policies.

For friends-only native play, GGRS is worth evaluating as an alternative to
maintaining the synchronization protocol. Its request-driven rollback API is a
plausible fit for this core. It is not a drop-in fix for lifecycle or presentation,
nor is switching to a P2P session equivalent to retaining the existing
server-authoritative architecture.

The initial gameplay goal is two players repeatedly pushing, dodging, dying, and
starting another round under controlled delay, with both the final outcome and
the visible experience making sense.

Do not automatically change hop timing or add input delay to make this milestone
easier. First establish whether the existing feel is viable at the intended
connection quality. See the follow-up notes for this distinction.

## External references

- Tony Cannon / GGPO, overview of prediction and rollback:
  `https://www.ggpo.net/`
- Jay Mattis / SnapNet, "Netcode Architectures Part 2: Rollback", April 18, 2023:
  `https://www.snapnet.dev/blog/netcode-architectures-part-2-rollback/`
- GGRS project README, request-driven Rust rollback implementation:
  `https://github.com/gschup/ggrs`
