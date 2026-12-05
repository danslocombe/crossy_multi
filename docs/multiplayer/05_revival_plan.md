# Revival plan — getting the multiplayer working again

**Audience:** future-you, returning to this cold after a long break.

**Premise:** the structural audit (`01_architecture.md`, `02_rollback_walkthrough.md`)
concluded the rollback machinery is sound. The historical desync was almost
certainly *either* a subtle protocol-edge-case bug *or* a hosting / TCP-layer
issue. This file is the plan to figure out which, and to fix it.

**Hard constraint set by the project:**
- Rollback is not negotiable. The game's pushing, lillipad-jumping, and
  collision feel break under any input latency above ~50ms. Non-rollback
  alternatives (snapshot interpolation, server-authoritative-no-prediction,
  lock-step with input delay) are off the table for the local player's own
  actions. They may be acceptable for *visualizing other players* — see step 7.

## The single most important thing

**Reproduce the bug on localhost with two browser tabs before changing any
code.** Everything else flows from this one experiment.

Why: the bug you remember is "rollback wasn't consistent." That has two
fundamentally different root-cause classes:
- **Code bug** — protocol edge case, race condition, math error. Fix is a
  patch in the codebase.
- **Hosting / network bug** — buffering proxy, TCP_NODELAY missing, jittery
  WebSocket transport. Fix is in your deployment, not your code.

These need different responses, and you waste weeks if you guess wrong.
Localhost-two-tabs eliminates the entire network and hosting stack, so it
cleanly partitions which world you're in. Spend two hours on this before
spending two days on anything else.

### How to run the localhost test

1. Start the server: `cargo run --release` from `web-server/`. It listens on
   `0.0.0.0:8080` (`web-server/src/main.rs:167`).
2. Build the web-client: `npm install && npm run build` from `web-client/`.
   Note: this almost certainly fails right now — see "Step 0" below.
3. The server serves `web-client/dist` from `SERVE_DIR_DEV`
   (`web-server/src/main.rs:103`) — adjust the path or pass it as the first
   argument.
4. Open two tabs at `http://localhost:8080` (or wherever the server points).
5. Have both join the same game. Move both around. Watch for desync.

If you see desync: protocol bug. Go to "Path A: protocol bug."
If you don't: hosting bug. Go to "Path B: hosting bug."

If the test is *unreliable* — sometimes desyncs, sometimes doesn't — that's
itself a strong signal. Most likely a timing-dependent race in the protocol
that masquerades as a hosting issue under load.

## Step 0: get the web-client to compile

Before anything else, fix the broken state the repo is in.

`web-client/src/client_seen_pushes.rs:41-42` calls `realise_pos` with 2
arguments; the function signature in `core/src/map/mod.rs:222` takes 3.
This was added when `realise_pos` had a different signature and was never
updated. Two reasonable fixes:
- **Delete the module.** `client_seen_pushes` is a debug visualisation
  showing pushes as colored lines. Not load-bearing. The cleanest move.
- **Fix the calls.** Pass `&state.rules_state.fst` as the third argument.
  Equivalent semantically.

I'd delete it — the simpler the codebase before reviving, the better.
Anywhere it's referenced (`web-client/src/lib.rs:12, 30, 92, 152, 256,
712-722`) needs corresponding cleanup. About 20 lines net negative.

Also check `RoundEndPredictor` (`web-client/src/round_end_predictor.rs`) —
it's an empty struct that's never used. Delete.

After this, verify `cargo build` works in all four crates. Verify `npm run
build` works in `web-client/`.

## Path A: protocol bug (localhost reproduces the desync)

If localhost reproduces it, the bug is in the protocol or the simulation
itself. The order of attack:

### A.1: Add structured divergence telemetry (do first, regardless of theory)

You cannot debug what you cannot see. The current logging is verbose but
free-form — you can't look at a session log and answer "how often did
`try_propagate_inputs` reject a snapshot?" without grepping and parsing.

Add three structured events. Each event should be a flexbuffers-serialized
struct logged to disk per session:

**On the server:**
```rust
// crossy_server.rs ~line 263, when input is requeued
ServerEvent::FutureInputRequeued {
    server_top_frame_id: current_frame_id,
    client_frame_id: update.frame_id,
    player_id: update.player_id,
    delta_frames: update.frame_id - current_frame_id,
}

// crossy_server.rs ~line 305, after successful input application
ServerEvent::InputAccepted {
    server_top_frame_id: current_frame_id,
    input_frame_id: update.frame_id,
    player_id: update.player_id,
    rebase_distance: current_frame_id - update.frame_id,
}
```

**On the client:**
```rust
// lib.rs in try_process_linden_server_message, when LKG mismatch detected
ClientEvent::LkgMismatch {
    client_top_frame_id: self.timeline.top_state().frame_id,
    server_top_frame_id: linden_server_tick.latest.frame_id,
    lkg_frame_id: linden_server_tick.lkg_state.frame_id,
    differing_player_ids: Vec<PlayerId>,
    differing_rules: bool,
}

// when try_propagate_inputs returns false
ClientEvent::PropagateRejected {
    client_top_frame_id: self.timeline.top_state().frame_id,
    server_top_frame_id: linden_server_tick.latest.frame_id,
    last_input_frame_id: linden_server_tick.delta_inputs.last().frame_id,
}
```

You probably want all of these exposed as a count in an in-game debug
overlay too — a tiny HUD showing `mismatches: 3 | rejections: 0 | requeues:
12 | rtt: 47ms` lets you eyeball whether something is wrong without leaving
the browser.

Once telemetry exists: run a 60-second localhost session with two tabs and
look at the counts. The shape of what's wrong tends to fall right out:
- Many `LkgMismatch` events but zero `PropagateRejected`: pure simulation
  divergence. Floats, iteration order, side effects in `Map`.
- Many `PropagateRejected`: clock-sync issue making the client run too far
  ahead/behind. Even on localhost this can happen if the wall-clock anchor
  drifts.
- Mismatches that always involve the same player_id: race in player join /
  leave handling.
- Mismatches that always involve `RulesState`: deterministic ruleset bug,
  likely around round transitions.

### A.2: Targeted determinism test

Independent of telemetry, write the deterministic-replay test from
`04_test_harness_proposals.md` H-1:

```rust
#[test]
fn timeline_replay_is_deterministic() {
    let inputs = generate_random_inputs(seed=42, frames=600);
    let mut a = Timeline::from_seed(GameConfig::default(), "test-seed");
    let mut b = Timeline::from_seed(GameConfig::default(), "test-seed");
    a.add_player(PlayerId(1), Pos::new_coord(8, 12));
    b.add_player(PlayerId(1), Pos::new_coord(8, 12));
    for input in &inputs {
        a.tick(Some(input.clone()), TICK_INTERVAL_US);
        b.tick(Some(input.clone()), TICK_INTERVAL_US);
    }
    assert_eq!(a.top_state(), b.top_state());
}
```

If this fails, the simulation is non-deterministic and rollback is
fundamentally broken. Until this passes nothing else matters. Likely
suspects in order:
- Floating-point in `dan_lerp` (`crossy_ruleset.rs:579`) — used for
  `raft_pos` and lobby ready time. WASM defines these to be bit-deterministic
  on x86 but on ARM (Apple Silicon) you can hit edge cases. Run on the
  actual targets you care about.
- `Map`'s `Arc<Mutex<MapInner>>` shared state. If the test setup somehow
  shares the same `MapInner` between `a` and `b`, the side-effects of
  generation interact. The fix is `Map::new` builds a fresh `MapInner`.
  Verify by checking `Arc::strong_count(&map.inner) == 1` after `new`.
- `PlayerIdMap` iteration. It's `Vec<Option<T>>`-indexed so should be
  deterministic, but worth a sanity check.

If it passes (likely), you've ruled out the worst case. Keep this test in
CI forever.

### A.3: Mock-network harness

This is the real workhorse. The full plan is in `04_test_harness_proposals.md`
section H-3, but the minimum-viable version:

```rust
struct Harness {
    server_inner: ServerInner,                  // refactored to expose tick_once
    clients: Vec<Client>,                       // existing wasm Client
    in_flight_to_server: VecDeque<(usize, ClientTick, u32)>,   // (deliver_at_tick)
    in_flight_to_clients: Vec<VecDeque<(usize, LindenServerTick, u32)>>,
    tick_count: u32,
    config: NetworkConfig,
}

struct NetworkConfig {
    one_way_latency_ticks: u32,
    drop_rate: f32,
    jitter_ticks: u32,
}

impl Harness {
    fn step(&mut self) {
        self.tick_count += 1;

        // 1. Each client produces ClientTick(s)
        for (client_idx, client) in self.clients.iter_mut().enumerate() {
            let msg = client.get_client_message_internal();
            if rand() > self.config.drop_rate {
                let deliver_at = self.tick_count + self.config.one_way_latency_ticks
                    + jitter(self.config.jitter_ticks);
                self.in_flight_to_server.push_back((client_idx, msg, deliver_at));
            }
        }

        // 2. Deliver any messages that have arrived
        while let Some((idx, msg, t)) = self.in_flight_to_server.front() {
            if *t > self.tick_count { break; }
            let (idx, msg, _) = self.in_flight_to_server.pop_front().unwrap();
            self.server_inner.queue_input(idx as u32, msg);
        }

        // 3. Server tick
        let snapshot = self.server_inner.tick_once();

        // 4. Broadcast snapshot (with jitter/drop)
        for (client_idx, _) in self.clients.iter().enumerate() {
            if rand() > self.config.drop_rate {
                let deliver_at = self.tick_count + self.config.one_way_latency_ticks
                    + jitter(self.config.jitter_ticks);
                self.in_flight_to_clients[client_idx].push_back((deliver_at, snapshot.clone()));
            }
        }

        // 5. Each client receives + ticks
        for (client_idx, client) in self.clients.iter_mut().enumerate() {
            while let Some((t, _)) = self.in_flight_to_clients[client_idx].front() {
                if *t > self.tick_count { break; }
                let (_, snap) = self.in_flight_to_clients[client_idx].pop_front().unwrap();
                client.recv_internal(CrossyMessage::LindenServerTick(snap));
            }
            client.tick();
        }
    }

    fn assert_consistency(&self) {
        // Compare each client's lkg-frame state against what server has
        // at that frame. Should match exactly.
    }
}
```

To make this work you need to refactor `Server::run` so that the loop body
is a function `tick_once(&mut self) -> Snapshot` you can call from a test
without the tokio infrastructure. That refactor is good for its own sake —
the run loop becomes 5 lines of "lock, call tick_once, sleep" — but it's a
day of careful work because of the mutex layout in `ServerInner`.

Once this exists, you can finally write tests like:
- Two clients, zero latency, no drop → no divergence ever.
- Two clients, 5 ticks one-way latency, 0% drop → no divergence after first
  N ticks.
- Two clients, 5 ticks one-way, 1% drop → divergence converges within M
  ticks of any drop event.
- Push interaction: P1 moves Up at frame F, P2 moves Up at frame F+1
  occupying same cell → both clients agree on the resolved push outcome.

The harness is **the** tool for actually fixing whatever the bug is. Without
it you're guessing. With it you can run a 5000-frame randomized scenario
in a second and catch a divergence at the exact frame it happens.

### A.4: Replace wall-clock sync with frame-id sync

Independent of bug-fixing, this is a structural simplification with high
leverage. Plan in detail:

#### What to delete
- `Client::server_start` field and the `Option<>` wrapper.
- `Client::server_start_lerping` — never used.
- `Client::estimated_latency_us` and `estimated_latency_us_lerping` (latency
  is observable from snapshot delta, no need to track separately).
- `Client::queued_time_info` and `process_time_info` entirely.
- `Client::should_get_time_request` and `Client::get_time_request`.
- `interop::TimeRequestPacket`, `TimeRequestIntermediate`, `TimeResponsePacket`,
  `TimeRequestEnd`.
- Server-side: the `TimeRequestPacket` handler in `queue_message`, the
  intermediate forwarding logic in `websocket_main` around lines 296-313.

That's a lot of code, all of it currently load-bearing in subtle ways. Net
deletion: ~150 lines.

#### What to add
A single `lead_frames` field on the client, an integer:

```rust
pub struct Client {
    ...
    target_frame_id: u32,   // updated each tick from server snapshot + lead
    lead_frames: u32,        // small adaptive integer, e.g. 3-12
}
```

Tick logic becomes:

```rust
pub fn tick(&mut self) {
    // Catch up if behind target
    while self.timeline.top_state().frame_id < self.target_frame_id {
        self.tick_inner();
    }
    // Process snapshots
    while let Some(snap) = self.queued_server_linden_messages.pop_back() {
        self.try_process_linden_server_message(&snap);
        // Update target based on server's view of where we should be.
        self.target_frame_id = snap.latest.frame_id + self.lead_frames;
        // Adaptive lead tuning:
        //   if server requeued any of our recent inputs as "future" → lead too big? actually too SMALL
        //     wait, let me think. Server requeues if input.frame_id > server_top.
        //     That means our input arrived stamped with frame F, but server was at F-1.
        //     We were predicting too far ahead. That means our lead was actually
        //     fine — we sent the input for frame F to land at server's frame F.
        //     The issue is the input arrived BEFORE server reached frame F.
        //     So our lead needs to be HIGHER (send for further-future frames)
        //     so that by the time the input arrives, server is past that frame.
        //     But typically you size the lead so that's NOT happening — requeue
        //     means lead is too small. Increase lead_frames.
        //   if server is applying our inputs at frames much earlier than top
        //     (rebase_distance > some threshold) → lead too big. Decrease.
    }
}
```

The lead-frames feedback loop needs the new telemetry from A.1 to drive it
sensibly. A simple PI-style controller in integer-frames-space:

```rust
// pseudo-code, run once per snapshot
let observed_rebase = snap.latest.frame_id - self.timeline.top_state().frame_id;
// observed_rebase > 0 → server is ahead, we're behind, increase target
// observed_rebase < 0 → we're ahead of server, decrease target

let server_says_my_last_input_was_at = snap.last_client_frame_id.get(my_id);
let my_top = self.timeline.top_state().frame_id;
let observed_lead = my_top - server_says_my_last_input_was_at;
// observed_lead is roughly (current_top - last_input_seen_by_server)
// We want this to be approximately self.lead_frames.

if observed_lead < self.lead_frames - 2 {
    self.lead_frames -= 1;  // we're falling behind, reduce expectation
}
if observed_lead > self.lead_frames + 4 {
    self.lead_frames += 1;  // we have buffer to spare, push lead higher
}
self.lead_frames = self.lead_frames.clamp(2, 30);
```

The exact formula matters less than the principle: the server's snapshot
already contains every signal you need — `latest.frame_id`,
`last_client_frame_id`, and the implicit "did this input land successfully"
information. There is no reason to overlay a separate ping subsystem.

#### What stays
- The LKG state mismatch detection and `rebase` (`lib.rs:392-420`).
- `try_propagate_inputs` for delta inputs.
- The 60Hz `tick_inner` loop.
- The push-physics, ruleset FSM, all of `core/`.

#### Why this might fix the bug even if you never identify it
The current `server_start` is locked at first-ping value (`lib.rs:336-340`).
Any clock skew that develops over a session — browser tab pause, OS clock
adjustment, server hosting time-correction — creates a permanent frame_id
offset that the protocol can't recover from. The frame-id-sync approach has
no such anchor: every snapshot resets the target, so drift cannot accumulate.

Estimated effort: 1-2 days, including the harness tests to make sure you
didn't break anything.

### A.5: Re-enable `should_reset` for hard-recovery cases

The `should_reset = false` line (`lib.rs:378`) silenced a hard-reset path
that fires when the rules state variant differs or the player count
mismatches. There are legitimate cases where soft `rebase` won't recover —
specifically when the LKG state is itself inconsistent with the client's
frame range (e.g., the server has cycled to a new round and the client is
still rendering the previous round).

The original conditions (commented at `lib.rs:375-377`):

```rust
// rules state variant changed?
let mut should_reset = self.untrusted_rules_state.as_ref()
    .map(|x| !x.same_variant(&linden_server_tick.rules_state))
    .unwrap_or(false);
// player count mismatch?
should_reset |= self.timeline.top_state().player_states.count_populated()
                != linden_server_tick.latest.states.len();
```

Re-enable these but with logging — when a hard reset fires, you want to
know about it. With the new telemetry from A.1, you'll know how often that
path triggers in practice.

## Path B: hosting bug (localhost is clean)

If localhost is clean, the bug is somewhere in the deployment stack. Things
to investigate, in order of likelihood:

### B.1: TCP_NODELAY and Nagle's algorithm

WebSockets run over TCP. By default, TCP enables Nagle's algorithm, which
buffers small writes for up to 200ms before sending. For a tick-rate-driven
protocol like this one, where each tick produces a small write, Nagle is
catastrophic — you get massive bursts of stalled snapshots followed by
floods.

Tokio's default for `TcpStream` is to *not* set `TCP_NODELAY`. The OS
default is to *enable* Nagle. So unless someone explicitly set
`set_nodelay(true)`, you're paying Nagle.

Verify by:
- `cargo grep set_nodelay` in this repo and warp's source.
- On the server, `ss -i state established '( dport = :8080 )'` and look at
  socket options.
- Run a `tcpdump` on the production server during a session and look at
  `tcp.flags.push` — if push flags are batched together at intervals, Nagle
  is firing.

Fix: warp doesn't expose a clean way to set this; you may need to drop
into raw `tokio::net::TcpListener`-level code or accept that warp's WS
upgrade path doesn't set TCP_NODELAY. The actual fix is to investigate
warp internals or migrate the WS handling to a more raw stack like
tokio-tungstenite directly.

### B.2: Reverse proxy buffering

If there's an nginx/Apache/Cloudflare/whatever between client and server,
those can buffer WebSocket frames. Cloudflare in particular is known to
add 100ms+ jitter on the WebSocket forwarding path because it's
optimised for HTTP request/response, not real-time streams.

Detection:
- Check production hosting setup. What's between the user and the warp
  process?
- If Cloudflare: try a direct connection bypassing it. Or use Cloudflare
  Spectrum (their TCP-passthrough product) for the WebSocket path.
- If nginx: ensure `proxy_buffering off` for the WS upgrade location and
  appropriate `proxy_read_timeout` settings.

### B.3: Geographic latency

The protocol assumes that with `lead_frames` properly tuned, clients can
absorb their RTT without divergence. But if you have international users
on a single region's server, RTTs of 200ms+ are unavoidable. At 60Hz that's
12 frames of one-way latency, which the current `lead_frames` (estimated
from initial ping) may not cover.

Detection: log RTT distribution. If users with desync issues correlate
with high RTT, it's geographic.

Fix: regional servers, or accept input lag for high-RTT users (the
adaptive lead-frames approach automatically tunes higher lead, which
manifests as higher input delay but no rollback divergence).

### B.4: Server CPU / tick consistency

If the server is starved for CPU, its 60Hz tick can slip — taking longer
than 16.67ms per tick. The current code uses `tokio::time::sleep` to pace
ticks but doesn't compensate for tick overruns. A server tick that took
50ms is still followed by a `sleep(remaining)` of ~0ms but the next tick
starts late, and that lateness compounds.

Detection: log per-tick wall-clock duration on the server, alert on >20ms.

Fix: more headroom. Profile `Server::run` and find the slow path. Likely
suspects: large `LindenServerTick` serialization, broadcast channel
overhead, log writes blocking the loop.

### B.5: WebSocket backpressure

When a slow client can't drain its inbound queue fast enough, the server's
broadcast channel (`tokio::sync::broadcast::channel(1024)` in
`crossy_server.rs:61`) drops messages with `RecvError::Lagged`. The
existing handler logs "lagged by X" but doesn't take action.

If a client lags, it misses snapshots. The next snapshot it processes is
out of order with what its local state expects, leading to weirdness.

Detection: log how often `Lagged` fires per client.

Fix: when a client lags, kick it. Better to disconnect than serve stale
state. Alternatively: prioritize more-recent snapshots over older ones (the
classical "send the latest, not the oldest" for state-snapshot transports).

## Step 6: ongoing maintenance and prevention

Once you're past the bug:

- **Keep the determinism test** in CI. It's the single best insurance
  against introducing new desync sources.
- **Keep the mock-network harness** with at least three scenarios: zero-
  latency, moderate-latency-no-drop, moderate-latency-with-drop. Run on
  every PR.
- **Keep the structured telemetry** with a server-side log retention of
  ~7 days. When users report issues, you have data to look at instead of
  guessing.
- **Document the rollback contract.** Write down (in code or in this
  folder) what `Timeline::simulate` is allowed to depend on (no globals,
  no clocks, no shared mutable state) and what it isn't. Future
  contributors will appreciate it.

## Step 7: scope-of-change ladder

If you have time for the full plan, do everything in order. If you only
have a weekend, here's the ladder of how much value you get for how much
effort:

| Effort | Action | Value |
|---|---|---|
| 30 min | Step 0: fix compile breakage | Required for anything else |
| 2 hrs | Localhost two-tab repro test | Splits problem in two |
| 1 day | Add structured telemetry (A.1) | Makes future debugging tractable |
| 1 day | Determinism test (A.2) + harness skeleton (A.3) | Foundation for any change |
| 2 days | Frame-id sync replacement (A.4) | High-leverage simplification |
| 1 day | Re-enable `should_reset` with logging (A.5) | Cheap recovery option |

Cumulative: a working week and you have a multiplayer system where:
- The protocol is simpler than today.
- Determinism is enforced by tests.
- Divergence is observable in real time.
- Hosting bugs can be diagnosed without changing code.
- The clock-anchor regression class is structurally impossible.

That's the goal state. Plan accordingly.
