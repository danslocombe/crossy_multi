# Rollback walkthrough — what actually happens to a player input

This is a frame-by-frame trace of how an input flows through the
`web-client ↔ web-server` system, with the exact functions and line numbers.
The point is to make the *implicit contract* of the rollback system explicit,
which is the first step to seeing where it breaks.

Conventions:
- "Frame F" = a frame_id integer.
- "tick" = one application of `Timeline::tick`, advancing one frame.
- "client" = the wasm client; "server" = the web-server.

## Step 1 — the client wants to move at frame F

The user presses Up. JS calls `Client::buffer_input_json("\"Up\"")`. The
client sets `local_player_info.buffered_input = Input::Up`
(`web-client/src/lib.rs:178-184`).

Note the gating: the input is only stored if `buffered_input == Input::None`.
A second key-press before the first is consumed is silently dropped.

## Step 2 — the client ticks frame F

`Client::tick` is called once per animation frame. Inside it, a fixed-step
loop advances the timeline until `current_time_us` (derived from
`server_start.elapsed()`) is no longer ahead of `top.time_us`
(`web-client/src/lib.rs:191-211`).

For each tick, `tick_inner` decides whether to apply the buffered input
(`web-client/src/lib.rs:259-295`):

```rust
let mut can_move = false;
local_player_id.map(|id| {
    self.timeline.top_state().get_player(id).map(|player| {
        can_move = player.can_move();
    });
});
…
if (can_move) {
    if buffered != None {
        local_input = buffered;
        buffered = None;
    }
}
player_inputs.set(local_id, local_input);
self.timeline.tick(Some(player_inputs), TICK_INTERVAL_US)
```

The input only enters the timeline at the frame where `can_move()` is locally
true. **This decision is made entirely on the client's predicted state.**
The server may disagree at that exact frame.

## Step 3 — the client sends the input

`Client::get_client_message_internal` walks every frame from
`last_sent_frame_id` to `top.frame_id` and sends a `ClientTick` for each
(`web-client/src/lib.rs:481-504`). The message contains:

```
ClientTick { time_us, frame_id, input }
```

where `input` is `state.player_inputs.get(local_id)` — possibly `Input::None`
on most frames.

So the wire actually carries a dense stream of one tick per frame, mostly
None, with the actual input on the single frame the client decided to apply
it.

## Step 4 — the server receives the input

`Server::queue_message` enqueues the message
(`web-server/src/crossy_server.rs:102-127`). On the next `Server::run` tick,
`receive_updates` drains the queue
(`web-server/src/crossy_server.rs:404-476`) and produces a list of
`(RemoteInput, receive_time)` tuples.

Then in the run loop body
(`web-server/src/crossy_server.rs:255-307`):

```rust
for (update, time) in client_updates.iter() {
    if (update.input == game::Input::None) {
        continue;          // empty inputs filtered out
    }
    if (update.frame_id > current_frame_id) {
        // input is from the future, requeue
    } else {
        nonempty_updates.push(...);
    }
}
…
inner.timeline.try_propagate_inputs(nonempty_updates, is_server=true);
```

Two filters here: empty inputs are dropped (so the server never re-broadcasts
an explicit "no input" event), and future-frame inputs are bounced back into
the queue. The future-frame case is supposed to be rare but happens because
the client's clock estimate can be slightly ahead.

## Step 5 — the server splices the input into its timeline

`Timeline::try_propagate_inputs` at `core/src/timeline.rs:212-279` does this
for each input:

```rust
if (state_mut.player_inputs.get(input.player_id) == Input::None) {
    if (state_mut.player_inputs.set(input.player_id, input.input)) {
        // input changed, mark frame for re-simulation
        resimulation_frame_id = min(resimulation_frame_id, input.frame_id - 1);
    }
}
```

Two important details:
- The `if (== Input::None)` guard means **a real input never overrides
  another real input**. Server-side this is fine because the server only
  receives one input per (player, frame) from the wire. But client-side it's
  the source of bug B-1 in `03_bugs_and_flaws.md`.
- The "earliest frame to resim from" is `input.frame_id - 1`, not
  `input.frame_id`. That's correct — we re-simulate forward starting from the
  state at frame `input.frame_id - 1`, applying inputs at `input.frame_id`.

If any input caused a change, `simulate_up_to_date` is called
(`core/src/timeline.rs:310-353`). This walks `start_frame_offset` down to 0
(remember: front of deque = newest):

```rust
for i in (0..start_frame_offset).rev() {
    let dt = states[i].time_us - states[i+1].time_us;
    let inputs = states[i].player_inputs.clone();
    let mut replacement = states[i+1].simulate(Some(inputs), dt, &self.map);
    // patch in late-joining and late-leaving players
    states[i] = replacement;
}
```

So existing per-frame `player_inputs` are preserved, and the simulation is
replayed using them. The dt is recovered from the original time_us deltas, so
time_us values are preserved exactly.

## Step 6 — the server broadcasts a snapshot

Once per tick, the server builds a `LindenServerTick`
(`web-server/src/crossy_server.rs:353-375`):

```rust
let lkg_frame_id = top.frame_id.saturating_sub(100);
let delta_inputs = inner.timeline.inputs_since_frame(lkg_frame_id);
let lkg_state = inner.timeline.try_get_state(lkg_frame_id).unwrap();

LindenServerTick {
    latest: top_state,
    lkg_state: lkg_state.clone(),
    delta_inputs,
    last_client_frame_id: per-player,
    rules_state: top.rules_state,
}
```

The "100 frames" is hard-coded with a `// FIXME: ...` comment. It is **not**
adaptive to the slowest client's actual lag.

## Step 7 — the client receives the snapshot

`Client::recv` deserializes it and pushes into a queue
(`web-client/src/lib.rs:445-473`). Then on the next `Client::tick`, the queue
is drained and each `LindenServerTick` is fed to
`try_process_linden_server_message`
(`web-client/src/lib.rs:373-432`):

```rust
let should_reset = false;     // dead branch — always false
…
if let Some(client_state_at_lkg_time) = timeline.try_get_state(lkg.frame_id) {
    let mismatch = lkg.player_states != local.player_states
                || lkg.rules_state != local.rules_state;
    if mismatch {
        log!("Mismatch in LKG! …");
        self.timeline = self.timeline.rebase(&lkg);
    }
}
self.timeline.try_propagate_inputs(delta_inputs, is_server=false);
```

`Timeline::rebase` (`core/src/timeline.rs:181-210`) builds a new timeline
starting from the server's LKG state, then re-ticks forward to match the
client's current frame_id, **using the client's own per-frame
`player_inputs`** from the discarded timeline:

```rust
new_timeline.states.push_back(base.clone());
while new_timeline.top.frame_id < current_frame_id {
    let mut inputs = PlayerInputs::default();
    if let Some(state) = self.try_get_state(new_timeline.top.frame_id + 1) {
        inputs = state.player_inputs.clone();
    }
    new_timeline.tick(Some(inputs), TICK_INTERVAL_US);
}
```

So a rebase replaces *position* but keeps *the player's predicted inputs* —
which means if the divergence was caused by a wrong predicted input, the
rebase pulls that input back into the new timeline and the divergence
returns.

## Step 8 — the client learns about a remote player's input

For other players, the client never predicted any input. Their slots in
`player_inputs` are `Input::None` for every past frame. When
`delta_inputs` arrives from the server,
`try_propagate_inputs(_, is_server=false)` writes them in (because the
existing slot was None), marks the frame for resim, and replays the timeline
forward. This is the path that *actually works correctly* — there's no
disagreement about what the input was.

## What this trace tells you

Pulling it all together:

1. **Local player input** is set at the frame the client decides it can move.
   That decision is locked in client-side. The server cannot correct it
   directly — the server only ever overwrites `Input::None` slots.

2. **Remote player input** flows cleanly because there's no local prediction
   to override.

3. **State** is reconciled by comparing the snapshot at server-LKG-frame to
   the client's state at the same frame, and rebasing if they differ. This is
   sound *if* the LKG frame is reachable in the local timeline. It is silently
   skipped if not (e.g., during a clock-skew event where the client is more
   than 100 frames out of sync).

4. **The client never confirms** that the server applied the input it sent.
   There's no ack frame, no "your input X at frame Y took effect on frame Z"
   message, no detection of "the server thinks I'm still in cooldown."

The asymmetry in (1) — server can't override a client-predicted input — is
the structural problem. Section `03_bugs_and_flaws.md` digs into the specific
ways that asymmetry manifests, plus other latent issues.
