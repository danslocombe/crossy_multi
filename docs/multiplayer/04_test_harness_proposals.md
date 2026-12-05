# Test harness and diagnostic proposals

Ordered by ROI: how much each helps you understand or fix the rollback
problem per unit of effort. Build top-down.

## H-1. Deterministic replay test (smallest possible, biggest payoff)

**Goal:** prove that `Timeline::simulate` is bit-deterministic, then build
on that foundation.

**Where:** `core/src/timeline.rs` `tests` module — currently empty except
for a helper.

**What:**

```rust
#[test]
fn timeline_replay_is_deterministic() {
    let config = GameConfig::default();
    let inputs_per_frame: Vec<PlayerInputs> = generate_random_inputs(seed=42, frames=600);

    let mut a = Timeline::from_seed(config, "test-seed");
    a.add_player(PlayerId(1), Pos::new_coord(8, 12));
    a.add_player(PlayerId(2), Pos::new_coord(10, 12));
    let mut b = a.clone();

    for input in &inputs_per_frame {
        a.tick(Some(input.clone()), TICK_INTERVAL_US);
        b.tick(Some(input.clone()), TICK_INTERVAL_US);
    }

    assert_eq!(a.top_state().player_states, b.top_state().player_states);
    assert_eq!(a.top_state().rules_state, b.top_state().rules_state);
    assert_eq!(a.top_state().time_us, b.top_state().time_us);
    assert_eq!(a.top_state().frame_id, b.top_state().frame_id);
}
```

**Why first:** if this fails, every other test is unreliable, and you have
direct evidence of a determinism bug — the most likely deep cause of
rollback divergence. If it passes (which I expect it does), you have a
foundation: the simulation is reproducible, so any divergence in the
networked stack is provably *not* a determinism issue.

**Watch for:** the `Map` is `Arc<Mutex<…>>` shared between clones. To make
the test really tight, build `b` from `Timeline::from_seed` using the same
seed string rather than cloning, so each timeline has its own `MapInner`.
That tests determinism of map generation too.

**Variants once this works:**
- Three timelines, each ticking with the same inputs but with
  re-simulation (call `try_propagate_inputs` on a sub-set of past frames,
  verify the top state still matches).
- Run the same scenario as a single tick stream, then as a tick + rollback
  to frame N + replay. Should produce identical top state.

## H-2. Rollback parity test ("rollback never changes the answer")

**Goal:** the central claim of rollback — that re-simulating from past
state produces the same result — must hold bit-exactly.

```rust
#[test]
fn rollback_produces_identical_state() {
    // Run a scenario forward.
    let mut original = build_scenario();
    let mut rolled_back = original.clone();

    let final_frame_id = original.top_state().frame_id;

    // For rolled_back, undo the last 30 frames by zeroing them out and
    // re-simulating with the original inputs.
    let inputs_to_replay: Vec<RemoteInput> = collect_inputs_in_range(
        &original, final_frame_id - 30, final_frame_id);

    // First, blank out the inputs in rolled_back, then propagate them back
    // in via try_propagate_inputs.
    blank_inputs(&mut rolled_back, final_frame_id - 30, final_frame_id);
    rolled_back.try_propagate_inputs(inputs_to_replay, /* is_server */ true);

    assert_eq!(original.top_state().player_states,
               rolled_back.top_state().player_states);
}
```

**Why:** isolates the timeline replay machinery from any networking. If
this fails, the bug is in `try_propagate_inputs` / `simulate_up_to_date`,
not in the network layer. If it passes, you have proof the rollback layer
is sound.

**Things this will catch that aren't obvious:**
- B-1 (input-overwrite logic) might cause this to silently no-op rather
  than re-simulate.
- B-7 (player add/remove asymmetry) shows up here when scenarios involve
  joins/leaves.
- Float-determinism issues in `dan_lerp` / `raft_pos` / lillipad x.

## H-3. Mock network "two clients + server" integration harness

**Goal:** the actual rollback bugs only manifest with real client-server
divergence. Stand up an in-process simulation of two clients and a server
exchanging serialized messages, so you can drive scenarios deterministically
without WebSockets.

**Shape:**

```rust
struct Harness {
    server: web_server::crossy_server::ServerInner, // or a thin wrapper
    clients: Vec<MockClient>,                       // ports of web_client::Client
    network: NetworkSim,                            // configurable latency, drop, jitter
}

impl Harness {
    fn step(&mut self) {
        // 1. Each client produces ClientTick(s) from its current top.
        // 2. Network delivers them to the server (with simulated latency).
        // 3. Server runs one tick, emits a LindenServerTick.
        // 4. Network delivers the snapshot back to clients.
        // 5. Each client runs one tick.
    }
    fn dump_divergence(&self) -> Vec<DivergenceReport> { … }
}
```

The `MockClient` is the existing `web-client::Client`, refactored slightly
so its `recv` and `get_client_message` can be called directly without
flexbuffers serialisation in the loop (or *with* it — keeps the wire
format on the test path).

**`NetworkSim`** controls:
- per-direction latency (constant, gaussian, or scripted),
- drop rate per packet,
- delivery order (FIFO / out-of-order),
- replay (deliver same message twice).

**`DivergenceReport`** at every step compares the LKG state in the most
recent `LindenServerTick` against the corresponding frame in each client's
timeline, and produces a structured diff:

```rust
struct DivergenceReport {
    frame_id: u32,
    client_id: SocketId,
    diffs: Vec<PlayerDiff>,
}
```

**Usage scenarios** (each becomes a test):
- Two clients, perfect network → no divergence ever.
- Two clients, 100ms latency, no loss → no divergence after first ~100
  frames.
- Two clients, 100ms latency, 5% loss → divergence converges within N
  frames.
- One client moves into another's path simultaneously (the push case) → the
  push lands and both clients agree on the outcome.
- One client's clock drifts +500ms over 5 seconds → divergence is detected
  and ideally corrected.

**This is the harness that actually answers "is it broken?"** Items above
are foundations to make this harness trustworthy.

**Why not put this in the web-server crate:** the web-server's `Server`
struct uses tokio mutexes and broadcast channels, which makes it awkward
to step deterministically. Either (a) refactor `ServerInner::run` to expose
a `tick_once` method that takes the queued messages as a parameter and
returns the snapshot, or (b) build a thin parallel implementation in the
test crate that calls into `Timeline` directly the same way the real server
does. (a) is the right answer for the long term — pure-function ticks are
testable and the I/O wraps them.

## H-4. Golden-state regression baseline

**Goal:** once you fix something, you don't want to undo the fix six months
later. Capture canonical states.

**Mechanism:** for a small set of scripted scenarios (each ~1 second of
play with deterministic inputs), serialize the `GameState` at every frame
and check it in as a snapshot file. Tests deserialize the file, run the
same scenario, and assert frame-by-frame equality.

**Tooling:** `flexbuffers` is already in the dependency graph. Or use
`ron` for human-readability — `GameState` derives `Serialize`/`Deserialize`
already.

**Cost of snapshots:** at 60 fps for 1 second, with N=2 players, each
state is maybe 200 bytes serialized. So 12 KB per scenario. Cheap.

**What to script:**
- Two players race forward, one is in front, the second pushes the first.
- A player on a lillipad gets pushed off.
- A player joins mid-round.
- A player disconnects during a push.

When a snapshot diff appears, the test prints which frame and which fields
changed — a very fast feedback loop for "did I just break determinism?"

## H-5. Live divergence detector (in-process, on by default in dev builds)

**Goal:** catch a divergence the moment it happens, not 30 seconds later
when the player notices a snap-back.

**Implementation idea:** every time the client receives a `LindenServer
Tick`, compute a fingerprint of its own state at the LKG frame and the
server's LKG state. The fingerprint is a stable hash over `player_states`
and `rules_state`. Push to a small ring buffer.

```rust
fn fingerprint(state: &GameState) -> u64 {
    // hash player ids, positions, move states, alive states, rules variant
}
```

If a mismatch is observed, *don't* silently skip and *don't* silently
rebase. Capture:
- the local state at LKG frame (cloned),
- the server's lkg_state,
- the inputs the local timeline has at that frame,
- the inputs the server's `delta_inputs` carries.

Dump that to a console log in dev builds, or to a file in the windows
build's `logs/` folder. This is the data you'd want when chasing a "feels
wrong" report — without it you're guessing.

**Where:** `try_process_linden_server_message` in
`web-client/src/lib.rs:373-432` already computes the mismatch — extend the
log line:

```rust
log!("Mismatch in LKG! frame_id {}", …);
log!("Local at lkg time {:#?}", client_state_at_lkg_time.player_states);
log!("LKG {:#?}", linden_server_tick.lkg_state.player_states);
```

…to also dump:
- which fields differ (a lightweight diff over `PlayerIdMap<PlayerState>`),
- the local vs remote inputs in the affected frame range,
- a one-shot fingerprint trail of the previous 30 frames so you can see
  *when* the divergence started.

## H-6. Replay-from-log harness

**Goal:** when a divergence is captured (H-5), be able to load it back into
the test environment and step through it.

**Mechanism:**
1. The dev-build client/server can be configured to write a per-game log
   of `(frame_id, server_top_state, client_inputs_received, snapshot_sent)`
   tuples.
2. A tool reads the log, reconstructs the server's input timeline, and
   replays it through `Timeline::tick + try_propagate_inputs` in isolation.
3. The reconstructed top state is compared at each frame against the
   captured top state.

**This is the "post-mortem" tool.** Once H-1 through H-5 are in place,
this is what you use to diagnose a real-world bug after the fact: "user
says they desynced at 13:42:08, here's the log, run the replay tool, see
what happened."

**Caveat:** for this to work, *every* source of nondeterminism must be in
the log. That means at minimum: incoming `ClientTick`s with their server-
receive timestamps, every player join/leave with the frame_id it occurred
at, and the seed. The log file becomes the canonical ground truth.

**`telemetry.rs` is roughly trying to be this.** It logs events but not in
a replayable structure. A small refactor to make it a structured event log
(JSONL or flexbuffers-per-line) would unlock this.

## H-7. Fuzz inputs against the simulator

**Goal:** find unexpected combinations of inputs that produce unwanted
states, especially around pushing.

**Mechanism:** classic property-based testing with `proptest` or
`quickcheck`. Generate random sequences of inputs for N players and assert
invariants on the resulting state:

- No two alive players occupy the same `Pos::Coord`.
- No player has `move_state = Moving { remaining_us > MOVE_DUR }`.
- `time_us = frame_id * TICK_INTERVAL_US` always.
- No player has both `pushing.is_some()` and `pushed_by.is_some()` in the
  same `MoveState::Moving`.
- Lillipad-mounted players never have x outside `[0, 20]` for more than a
  configurable threshold.

This is a safety-net for the simulation itself, not the rollback layer —
but a desync caused by simulation invariant violation is indistinguishable
from a desync caused by the rollback layer, so ruling out the former lets
you focus on the latter.

## H-8. Tooling: a "divergence overlay" for the live game

**Goal:** when the user is debugging, give them visibility.

**Mechanism:** an in-game overlay (toggleable with backtick or similar)
that shows:
- current frame_id,
- server top frame_id (estimated),
- LKG frame_id,
- last 30 frames as a strip with three rows: local input, server input,
  match/mismatch indicator,
- ping (already tracked by `Telemetry_PingOutcome`).

The strip alone would have made a lot of these issues visible.

## Suggested ordering and time budget

If you have ~1 day: H-1 + H-2 alone. Foundation, low risk, catches the
most common bug class.

If you have ~3 days: add H-5 (live divergence detector) and the structured
mismatch log. You'll learn what's actually going wrong in real games.

If you have ~1 week: add H-3 (mock network) plus a refactor of
`Server::run` to expose `tick_once`. This is the test harness that lets
you actually develop fixes for B-1 through B-4 with confidence.

H-4, H-6, H-7, H-8 are nice-to-haves once the core machinery is solid.

## What I would NOT build

- A full record-and-replay system before the determinism foundation
  exists. You'll spend forever debugging the recorder.
- Any test that depends on real WebSockets or real wall-clock timing.
  Always inject the clock and the network.
- A reconciliation algorithm (lock-step, eventual consistency, etc.)
  before you can measure divergence quantitatively. You can't fix what
  you can't see.
