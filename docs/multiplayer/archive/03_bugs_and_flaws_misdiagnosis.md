# Bugs and design flaws

Severity legend:
- **Critical** — directly causes consistent rollback failure or divergence.
- **Major** — significantly contributes to the "feels wrong" symptom or
  prevents diagnosis.
- **Latent** — currently dormant but waiting for someone to depend on it.
- **Code-hygiene** — wouldn't bite tomorrow but makes audits and changes
  harder.

## Critical

### B-1. `try_propagate_inputs` only writes empty slots, so client predictions are never corrected
*File:* `core/src/timeline.rs:242-256`

```rust
if (state_mut.player_inputs.get(input.player_id) == Input::None) {
    if state_mut.player_inputs.set(input.player_id, input.input) { … }
}
```

The intent is documented above: "make sure we aren't overriding an actual
input with an empty one sent by the server." But the comment also flags this
as `@TEMPORARY please cleanup`, and the consequence is severe: when the
client's own prediction populates a slot, **server-confirmed reality cannot
overwrite it**. The system has no path to ever say "your prediction was
wrong."

A client's local prediction of "I pressed Up at frame 200" stays in the
timeline forever, even if the server simulated the same frame and decided
the input was None (because the player was, say, mid-move on the server).

**Fix direction:** distinguish "no input" from "no information yet."
Concretely, either:
- introduce an explicit `Input::Unknown` variant alongside `Input::None`,
  and only refuse to overwrite `Unknown`; or
- store inputs separately from the timeline, in a per-frame buffer that the
  server treats as authoritative for any frame it has confirmed.

### B-2. State reconciliation is silently skipped when client and server clocks diverge by more than 100 frames
*Files:* `core/src/timeline.rs:281-308`, `web-client/src/lib.rs:392-420`,
`web-server/src/crossy_server.rs:357`

The server's LKG (last-known-good) frame is hardcoded to `top.frame_id - 100`.
On the client side:

```rust
if let Some(client_state_at_lkg_time) = timeline.try_get_state(lkg.frame_id) {
    // compare and rebase
}
```

If the client doesn't have a state at that frame_id (because it's behind, or
because it pruned that part of the buffer), this branch is just skipped.
There's no else clause, no warning, no fallback — the snapshot is silently
discarded for state-reconciliation purposes.

The server-side comment even acknowledges this:

```rust
// FIXME: We currently take -100 frames, we could do something smarter with
// the min last send time of clients
let lkg_frame_id = inner.timeline.top_state().frame_id.saturating_sub(100);
```

So during any of the following, reconciliation can quietly stop working:
- the first ~100 frames of a session (LKG frame_id is `0` due to
  `saturating_sub`, and the client may not have a frame 0 if it was reset);
- right after a `from_server_parts_exact_seed` reset, where the client's
  timeline starts at the server's "latest" frame and has no history to
  compare against;
- after a tab visibility change where the browser pauses the client;
- under sufficient packet loss that the client's tick advancement runs ahead
  of confirmation.

**Fix direction:** make the LKG frame relative to per-client `last_client_
frame_id` (the server already tracks this and ships it in
`last_client_frame_id`!). And on the client side, log loud when the LKG
frame can't be resolved, with the relevant frame_ids — that turns this from
silent failure into a debuggable event.

### B-3. `rebase` re-injects the same predicted inputs that may have caused the divergence
*File:* `core/src/timeline.rs:181-210`

The `rebase` function is the client's response to a state mismatch at the
LKG frame. It throws away the old state history but *keeps the per-frame
inputs*:

```rust
if let Some(state) = self.try_get_state(new_timeline.top.frame_id + 1) {
    inputs = state.player_inputs.clone();
}
new_timeline.tick(Some(inputs), TICK_INTERVAL_US);
```

If the client predicted Up at frame 200 and the server says "no, Up did
not happen at 200", what the client does is:
1. detect the state mismatch (good);
2. rebase from server LKG (good);
3. replay forward using its own old `player_inputs`, which still contain
   the bogus Up at frame 200 (not good).

The new timeline ends up at the same divergent state, so on the next server
snapshot the same mismatch fires, the client rebases again, and so on. In
practice this presents as visible position-jitter or repeated snap-backs.

**Fix direction:** rebase should re-derive local player inputs from a
"committed inputs" buffer (only ones the local player has *queued* for send,
not ones the timeline computed during simulation). Better still: combine
with the fix for B-1 so that server-confirmed inputs flow into the rebased
timeline cleanly.

### B-4. Local input is committed to a frame that the server may not agree on
*File:* `web-client/src/lib.rs:262-294`

```rust
let mut can_move = false;
local_player_id.map(|id| {
    self.timeline.top_state().get_player(id).map(|player| {
        can_move = player.can_move();
    });
});
…
if (can_move) {
    if buffered != None { local_input = buffered; … }
}
player_inputs.set(local_id, local_input);
self.timeline.tick(Some(player_inputs), TICK_INTERVAL_US);
```

The frame an input is "applied at" is decided by client-side prediction.
If the client's predicted state at frame F has `can_move() == true` but
the server's actual state at frame F has `can_move() == false`, the server
silently drops the input on the floor (the player is still in
`MoveState::Moving` or has cooldown left, so `try_move` is never called —
see `core/src/player.rs:142-149`).

This is the same root issue as B-1 from a different angle. Even if B-1 were
fixed (server can override the client's prediction), the input would be
overridden to `None` and the player's intended action would just be lost.
You probably want input *intent* preserved across frames until the server
tells you it landed.

**Fix direction:** send inputs decoupled from frame-of-application. Have the
client send "the player wants to go Up; this is my best-guess frame, but
please apply it on whatever frame the player can actually move." The server
then resolves the timing and includes the resolved frame in the snapshot.
This is closer to how Quake-style command queues work.

## Major

### B-5. The future-input requeue can starve indefinitely
*File:* `web-server/src/crossy_server.rs:263-286`

When a client's input arrives with `frame_id > server.top.frame_id`, the
server requeues it:

```rust
if (update.frame_id > current_frame_id) {
    println!("WARNING: Future input, …");
    let socket_id = inner.get_socket_id_by_player(update.player_id).unwrap();
    self.queue_message(CrossyMessage::ClientTick(vec![ClientTick { … }]),
                       socket_id).await;
}
```

Two issues:
- The requeue doesn't carry the receive_time forward, so the next-loop
  receive_time is "now" — making the latency calculation in the log line
  meaningless on the second pass.
- If `update.frame_id` permanently sits above `current_frame_id` (because of
  a client clock skew that doesn't self-correct, or because the server is
  catching up after lag), the input gets re-queued on every tick. There's
  no expiry, no max retry, and no safety valve. The queue will grow.
- `get_socket_id_by_player(update.player_id).unwrap()` — if the player has
  disconnected between receive and requeue, this panics.

**Fix direction:** drop the requeue entirely. If the input is from the
future, buffer it in a `Vec<RemoteInput>` keyed by frame_id and apply it
when the server's frame catches up. That also gives you natural rate limiting
and a clear point to detect persistent skew.

### B-6. Filtering empty inputs at the server boundary breaks the input timeline contract
*File:* `web-server/src/crossy_server.rs:259-261`

```rust
if (update.input == game::Input::None) {
    continue;
}
```

The server explicitly drops `Input::None` packets. Combined with B-1, this
means the server can never tell a client "for frame 200, no input
happened." This is part of why the comment in `try_propagate_inputs`
reads "the server has been sending empty inputs to debug" — somebody
already discovered this gap.

The asymmetry is also a perf optimization (mostly the wire is `None`, so
why send them?) — but the cost is reconciliation correctness.

**Fix direction:** the wire format should distinguish "I confirm input was
None at frame F" from "I have no information about frame F." A run-length
encoding like `(start_frame, end_frame, input)` collapses runs of None
without ambiguity. Or attach a per-player `confirmed_through_frame` field
so the client knows which frames the server has decided.

### B-7. Players added or removed mid-rollback are patched at the top, not at their join frame
*Files:* `core/src/timeline.rs:108-122`, `core/src/timeline.rs:319-346`,
`web-server/src/crossy_server.rs:309-328`

`Timeline::add_player` mutates only the top state. `simulate_up_to_date`
then has bespoke logic to forward-fill new players and prune late-removed
players when re-simulating:

```rust
// Add any newly added players between existing state_i+1 and state_i
for (id, player_state) in self.states[i].player_states.iter() {
    if (!replacement_state.player_states.contains(id)) {
        replacement_state.player_states.set(id, player_state.clone());
    }
}
// Prune any removed players … but only on server side
if (is_server) { … }
```

The asymmetry is suspicious. On the client side, when a remote player
disconnects, the server broadcasts an LKG state without that player. If the
client rebases from that LKG state, it'll re-add the player on every frame
through `simulate_up_to_date` because their entry in `states[i]` is still
there. So the rebase ends up "remembering" the dead player.

`Timeline::remove_player` (`timeline.rs:113-122`) does walk every state and
remove the player, but it's only called from the server path. The client
never calls it; it relies on rebase to bring the LKG state in, which doesn't
prune.

**Fix direction:** make `simulate_up_to_date` apply prune logic on both
sides, OR have the client explicitly call `remove_player` when it sees a
player disappear from a server snapshot.

### B-8. The client may never set `server_start`, blocking all reconciliation
*File:* `web-client/src/lib.rs:194-256, 297-371*

`Client::tick` only advances the simulation and processes server messages
inside `if let Some(server_start) = self.server_start { … }`. `server_start`
is `None` until the first time-request handshake completes successfully:

```rust
if (self.server_start.is_none()) {
    self.server_start = Some(new_server_start);
}
```

If the time-request RTT is unusually high or the first time response is
lost, the client's main loop is a no-op. Server snapshots accumulate in
`queued_server_linden_messages` (which uses `push_front` / `pop_back` —
unbounded) and the user sees a stalled game.

There's no timeout, no retry, and no fallback to "use the
constructor-provided latency estimate."

**Fix direction:** initialize `server_start` from the constructor parameters
unconditionally; let subsequent time-requests refine it via
`server_start_lerping`. The current code already computes a `new_server_
start` value at construction time (`web-client/src/lib.rs:116`) but throws
it away (`server_start: None`).

### B-9. `reset_positions` mutates `player_states` in place, but that path is also the rules tick — and the rules tick is called *every* simulation, including re-simulation
*File:* `core/src/crossy_ruleset.rs:319-321`

```rust
println!("CALLING RESET_POSITIONS BEFORE {:#?}", player_states);
reset_positions(player_states, ResetPositionTarget::RacePositions);
println!("CALLING RESET_POSITIONS AFTER {:#?}", player_states);
```

These println!s fire on every transition into RoundWarmup. During rollback
they fire repeatedly. That is just debug noise — but the more concerning
thing is that the `reset_positions` call is destructive on the
`player_states` map, and it runs *during* simulation. As long as
`GameState::simulate` clones the previous state and then mutates the clone,
this is safe; but if any future caller reuses a `GameState` reference, the
side-effect-on-clone pattern is a footgun. Worth a comment in the code, at
minimum.

The visible symptom right now is just spam in the server log every time the
state machine flips through RoundCooldown.

## Latent

### B-10. `client_seen_pushes.rs` calls `realise_pos` with the wrong arity — the web-client probably doesn't compile
*Files:* `web-client/src/client_seen_pushes.rs:41-42`,
`core/src/map/mod.rs:222-235`

```rust
// client_seen_pushes.rs
pusher_pos: timeline.map.realise_pos(state.time_us, pusher_pos),
pushee_pos: timeline.map.realise_pos(state.time_us, pushee_pos),

// map/mod.rs
pub fn realise_pos(&self, time_us: u32, pos: &Pos, ruleset_fst: &CrossyRulesetFST)
    -> PreciseCoords
```

Two args vs three. Either there was once a 2-arg overload that's been
deleted, or this code was written speculatively and never tested. Given the
user's statement that the project moved off the browser MP version, this is
consistent with "left in a broken intermediate state."

**Fix direction:** confirm the web-client doesn't build, then either delete
`client_seen_pushes` (it's a debug visualisation, not load-bearing) or fix
the call sites.

### B-11. `RoundEndPredictor` is an empty struct
*File:* `web-client/src/round_end_predictor.rs`

```rust
#[derive(Default)]
pub struct RoundEndPredictor {}
```

A scaffold for a feature that never landed. Imported and constructed in the
client (`lib.rs:25, 153`) but never read or written. Costs almost nothing,
but it's a misleading name — a future reader will assume a round-end
predictor exists.

**Fix direction:** delete or fill in with the obvious idea (predict round
ending early when local prediction puts a player past the win condition,
to start fade-outs without waiting for server confirmation).

### B-12. `InputHistory` in the server is dead
*File:* `web-server/src/crossy_server.rs:54, 537-561`

`InputHistory` is added to `ServerInner`, never written to, but exposes
useful queries (`inputs_since_time`, `inputs_since_frame`). Looks like the
beginnings of a refactor to detach input storage from the timeline. Useful
seed for a future cleanup.

### B-13. `Map` is shared across timeline clones via `Arc<Mutex<…>>`
*File:* `core/src/map/mod.rs:97-114`

`Timeline::clone()` (and `rebase`'s explicit `self.map.clone()`) clones an
Arc, which means every cloned timeline shares the same `MapInner`. Rows are
append-only and deterministic from `(seed, round_id, row_id)`, so this is
safe today, but:
- it's surprising to a reader who expects timeline cloning to give
  full state isolation;
- if someone in future adds row mutation (e.g., destroyable trees,
  procedural events), this becomes a correctness bug overnight;
- it makes test setup awkward — there's no way to compare two independent
  map states from the same seed without using `exact_seed` and trusting that
  generation is bit-deterministic.

**Fix direction:** at minimum, document the contract on `Map`. Better, deep-
clone `MapInner` in `Map::clone`, or use a `Cow<…>` strategy. The append-
only invariant is implicit and load-bearing — write it down.

### B-14. `MOVE_COOLDOWN_MAX = 1`, effectively disabling cooldown
*File:* `core/src/player.rs:80-83`

```rust
//pub const MOVE_COOLDOWN_MAX: u32 = 150_000;
//pub const MOVE_COOLDOWN_MAX: u32 = 7 * (1_000_000 / 60);
pub const MOVE_COOLDOWN_MAX: u32 = 1;
```

The cooldown gate is essentially zero — the player can re-issue a move the
moment they finish a current move. Any reconciliation logic that depends on
"the player is in cooldown so the input is rejected" doesn't fire. Whether
this is intentional gameplay or a debug-leftover is unclear; the commented
constants suggest this was tuned and tweaked.

If gameplay relies on this being zero, then B-4's "drop the input because
can_move is false" essentially only triggers on the `MoveState::Moving`
half — not on cooldown — making the desync window narrower than it could
be.

## Code hygiene

### B-15. Multiple TICK_INTERVAL_US definitions
- `core/src/timeline.rs:11`: `pub const TICK_INTERVAL_US : u32 = 16_666;`
- `web-server/src/crossy_server.rs`: imports it from `crossy_multi_core::timeline::TICK_INTERVAL_US` (good)
- `web-client/src/lib.rs:48`: `const TICK_INTERVAL_US : u32 = 16_666;` — duplicate constant, not imported.

These are equal today but trivially can drift. The web-client has its own
copy.

### B-16. Disabled / commented tests in `core/src/timeline.rs`
*File:* `core/src/timeline.rs:406-418*

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::*;
    fn clone_timeline(timeline: &Timeline) -> Timeline { … }
}
```

A `tests` module exists but has only a helper function. Compare to
`core/src/game.rs` which has four tests but none for rollback. Given the
user's pain point, this is the obvious place to put a deterministic
rebuild-from-inputs test. See `04_test_harness_proposals.md`.

### B-17. Inconsistent `unsafe` static globals
*File:* `core/src/lib.rs:6-15`

The DEBUG_LOGGER is a `static mut` with manual unsafe access. This is fine
for a single-threaded init at startup, but the server is multi-threaded.
`set_debug_logger` is called from `main` once, and after that it's only
read, so it works in practice. With Rust 2024 edition this pattern would be
a hard error; it's a small ergonomic issue.

### B-18. No validation that a `LindenServerTick` matches the receiving game
*File:* `web-client/src/lib.rs:445-473`

The server can broadcast snapshots from any game, but the client trusts
that it only receives messages from the game it joined. With the
broadcast channel architecture this is fine in practice, but a sanity check
on `seed` or `game_id` once per snapshot would make a whole class of
"wrong game" bugs impossible.

## What I expect the user actually felt

Most of these don't independently produce a "rollback feels off" symptom on
their own. The combination that probably did is:

1. B-1 + B-4 + B-5: a client predicts a move, sends it; the server doesn't
   apply it (due to timing); the client never finds out; a state mismatch
   builds up.
2. B-2 + B-3: the state mismatch goes uncorrected because either the LKG
   frame isn't reachable (B-2) or because the rebase replays the same wrong
   inputs (B-3).
3. The user sees "snap-back" or "ghost movement" or "the other player
   teleports", concludes "rollback is broken", and tries to fix at the
   timeline-mechanics layer — where the bug isn't.

That's why the prompt felt unfair: the timeline-replay mechanism is
basically right. The bugs are at the *boundaries* feeding into it.
