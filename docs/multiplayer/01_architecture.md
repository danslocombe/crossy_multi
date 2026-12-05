# Architecture map

Four crates, three deployment targets, one shared simulation.

```
                        ┌────────────────────────┐
                        │        core/           │
                        │   pure Rust, no I/O    │
                        │                        │
                        │  Timeline ─ ring of    │
                        │   GameState (rollback) │
                        │  GameState.simulate()  │
                        │  Map (Arc<Mutex<…>>)   │
                        │  CrossyRulesetFST      │
                        │  PlayerIdMap, etc.     │
                        └─────────┬──────────────┘
                                  │ used by all
            ┌─────────────────────┼──────────────────────┐
            │                     │                      │
            ▼                     ▼                      ▼
   ┌────────────────┐    ┌────────────────┐    ┌──────────────────┐
   │  web-server/   │    │  web-client/   │    │     windows/     │
   │  Rust binary   │    │  Rust → wasm   │    │  Rust + raylib   │
   │  warp + tokio  │    │  + JS frontend │    │  Steam, gamepad  │
   │                │    │                │    │                  │
   │  Authoritative │    │  Predictive    │    │  Single-machine  │
   │  60Hz tick     │    │  client        │    │  couch coop      │
   │                │    │                │    │                  │
   │  Owns Timeline │    │  Owns Timeline │    │  Owns Timeline   │
   │  Receives      │    │  Sends ticks,  │    │  Never rolls     │
   │  ClientTicks,  │    │  receives      │    │  back — pushes   │
   │  broadcasts    │    │  LindenServer- │    │  inputs straight │
   │  LindenServer- │    │  Tick, runs    │    │  into            │
   │  Tick at 60Hz  │    │  rebase()      │    │  Timeline.tick   │
   └────────────────┘    └────────────────┘    └──────────────────┘
```

## What each crate owns

### `core/` — the simulation

Self-contained, no networking, no I/O except the global `DebugLogger` hook.
Designed so both client and server can advance the same simulation
deterministically given the same input sequence.

The important pieces:

- **`Timeline`** (`timeline.rs`) — a `VecDeque<GameState>` of up to 512
  states (was 128 — bumped at line 9). Newest at front, oldest at back.
  Provides `tick()` to advance, `try_propagate_inputs()` to splice old inputs
  in and re-simulate forward, `rebase()` to swap in a fresh base state.
- **`GameState`** (`game.rs`) — `time_us`, `frame_id`, `PlayerIdMap<PlayerState>`,
  `RulesState`, and the `PlayerInputs` that produced this frame. `simulate()`
  is `&self -> Self`, takes inputs and dt, advances by one tick.
- **`Map`** (`map/mod.rs`) — wraps an `Arc<Mutex<MapInner>>`. Rows are generated
  lazily and append-only, keyed by `(seed, round_id, row_id)`. **The map state
  is shared across timeline copies because cloning a `Map` only clones the Arc.**
  Important: this means rolling back the timeline does *not* roll back the map,
  but since rows are deterministic from `(seed, round_id, row_id)` and the cache
  is monotonic, this should still be deterministic.
- **`CrossyRulesetFST`** (`crossy_ruleset.rs`) — finite-state machine for round
  flow: `Lobby → RoundWarmup → Round → RoundCooldown → … → EndWinner → Lobby`.
  Mutates `player_states` in place during transitions (e.g. `reset_positions`).
- **`PlayerInputs`** — a `Vec<Input>` indexed by `PlayerId.0`. `Input::None`
  is the default. **The fact that "no input" and "haven't heard yet" share a
  representation is the root cause of several reconciliation bugs** — see
  `03_bugs_and_flaws.md`.
- **`telemetry.rs`** — append-only logger, server-side only. The web-client
  pushes telemetry messages over the wire and the server writes them to
  `logs/{game_id}.log`.

Invariants the rest of the system relies on:

- `GameState::simulate` is pure: same inputs + same starting state + same map
  → same next state. **Iteration order over `PlayerIdMap` is `Vec<Option<T>>`-
  index-ordered, so deterministic.**
- All ticks use `TICK_INTERVAL_US = 16_666` (≈60 Hz). `time_us` and `frame_id`
  always advance by exactly this amount; `time_us = frame_id * 16_666`.
  This is critical because lillipad x-positions and car positions are
  functions of `time_us`, so any drift in dt would cause divergence.

### `web-server/` — the authoritative server

Single Rust binary using `warp` and `tokio`. One `Server` per game
(`crossy_server::Server`), spawned by `GameDb::new_game`.

Server tick loop (`Server::run`):
1. Lock inner state.
2. Catch up: while wall-clock has advanced past `last_state.time_us +
   TICK_INTERVAL_US`, call `timeline.tick(None, TICK_INTERVAL_US)`. Note: the
   server ticks with **no inputs** initially.
3. Drain the queue of `ClientTick` messages received over WebSocket.
4. Drop empty inputs, drop future-frame inputs (re-queue them — see flaws doc).
5. Call `timeline.try_propagate_inputs(non_empty_inputs, is_server=true)`. This
   sets the inputs at their respective past frames and re-simulates forward.
6. Add new players (at top frame), drop disconnected players (at top frame).
7. Build a `LindenServerTick` containing:
   - `latest`: top state's frame_id, time_us, player states.
   - `lkg_state`: the full `GameState` from `top.frame_id - 100`.
   - `delta_inputs`: every non-None input known to the server since
     `top.frame_id - 100`.
   - `last_client_frame_id`: per-player, the highest frame_id we've heard from
     them.
   - `rules_state`: top-level rules state.
8. Broadcast on `tokio::sync::broadcast::Sender` to all subscribed websockets.
9. Sleep until next tick.

Time-sync is a separate channel: `TimeRequestPacket` round-trips through the
server with hardware-ish timestamps so the client can NTP-style estimate the
server's clock.

### `web-client/` — the wasm client

Compiled to wasm via `wasm-bindgen`, called from JavaScript in
`web-client/js/`. Per `Cargo.toml` it's labelled `rust-webpack-template` —
suggesting it was bootstrapped from a template and never renamed.

Lifecycle:
1. JS calls `Client::new(seed, server_frame_id, server_time_us, latency)` to
   build a `Timeline` starting at frame 0.
2. JS calls `client.tick()` once per animation frame. Inside, the client:
   - advances its own timeline forward until `current_time_us > top.time_us`,
   - pulls server messages off the queue (`recv()`),
   - tries to apply each one via `try_process_linden_server_message`,
   - re-queues messages that contained future inputs.
3. JS calls `client.buffer_input_json(...)` when a key is pressed. The client
   stores it in `local_player_info.buffered_input`. On the next `tick_inner`
   where `can_move()` is true, the input is consumed and written into the
   `PlayerInputs` for that frame.
4. JS calls `client.get_client_message()` to get a `ClientTick` batch covering
   every frame from `last_sent_frame_id` to `top.frame_id`. The frame's
   `PlayerInputs.get(local_id)` is what gets sent.

Reconciliation logic is in `try_process_linden_server_message`. There's a
disabled `should_reset` branch (always false), then:
- look up the local state at the server's LKG frame,
- if `player_states` or `rules_state` mismatch, call
  `timeline.rebase(&server.lkg_state)` which replays from server-known good
  state using locally-stored inputs,
- finally, call `try_propagate_inputs(server.delta_inputs, is_server=false)`.

### `windows/` — couch-coop offline build

This is the released-game build. It uses the `core` crate but **never invokes
rollback**. There's no networking. `Client::tick` does:

```rust
let (inputs, new_players) = self.player_input_controller.tick(...);
self.timeline.tick(Some(inputs), TICK_INTERVAL_US);
```

Inputs come from local sources (keyboard, gamepads, Steam Input). Each
`PlayerLocal::update_inputs` checks `top.player_states.get(self.player_id)
.can_move()` and only commits the input if true. Otherwise the input sits in
`buffered_input` until a future frame.

Because the windows build never calls `rebase` or `try_propagate_inputs`,
**the rollback-physics issues the user remembers do not affect the released
game**. The audit below applies to the web-client/web-server pair, which is
what the user spent a long time trying to make consistent.

## What "rollback" means here

This codebase implements something closer to **server-authoritative
client-side prediction with delta-input replay**, not classical fighting-game
rollback netcode. The key differences:

- Classical rollback: peers exchange inputs only, each peer re-simulates from
  the last known synchronized state forward whenever a remote input arrives.
- This codebase: server runs the authoritative simulation, also broadcasts
  state snapshots; clients predict locally and reconcile against snapshots.

The "rollback" in the user's prompt is the `Timeline::try_propagate_inputs`
+ `simulate_up_to_date` machinery, which is the same shape as rollback netcode
(go back to frame N, fix inputs, replay forward) but is in service of state
reconciliation, not pure peer-to-peer determinism.

## Why this matters for the rest of the audit

The architecture has the right *shape* — it just doesn't close the loop on
input-level corrections. Most of the bugs in `03_` are not in the rollback
mechanics themselves but in the boundaries: how inputs get into the timeline,
how they get sent over the wire, and how state-mismatches get translated back
into input-level decisions.
