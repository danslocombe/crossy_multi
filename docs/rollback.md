# Rollback sessions

`rollback/` (`crossy_rollback`) runs the core simulation as one of several peers, each on its own machine, with
rollback: no input delay by default, and no machine in charge. It depends only on `core` (and re-exports it), does
no IO, and knows nothing of rendering. Background and the decisions behind it: `docs/multiplayer-reassessment/`.

## The model (GGPO's)

- Every peer simulates the same frames from the same start state, map seed and inputs. `GameState::frame_id` is
  the frame; there is no shared clock.
- `S_f = simulate(S_(f-1), I_f)`: frame f's inputs advance the state after frame f - 1. A session starts at its
  start state's frame; inputs start at the frame after.
- Each peer sends its own players' input for **every** frame, empty ones included, to every other peer, resending
  everything not yet acknowledged. A missing input therefore always means "not arrived yet".
- A remote peer's unknown input is predicted as no new press (`PeerInput::default()`): hops already under way
  carry on in the simulation, but nobody starts a new one.
- When a real input arrives that differs from what a simulated frame used, the session corrects that frame's
  inputs in its `Timeline`, which goes back to the state before and replays to the current frame (next `update`).
  That's the only correction: no snapshots are sent during play and nothing is overwritten from outside.
- A frame is **complete** once every peer's inputs for it are known, and **confirmed** once it can never change:
  complete, and not past the coordinator's announced **stable** frame (see Lifecycle). Confirmed frames are
  checksummed (`checksum`, FNV of the bincode encoding of the `GameState`) and peers compare them.
- A session never runs more than `max_prediction` (8) frames past its complete frame, or `history` (72) past its
  confirmed frame: past that it stalls until inputs (or the coordinator's word) arrive. A slow or lagging peer makes
  the others wait; it never makes them diverge.
- Time sync: each peer estimates how many frames ahead of each other peer it is (their reported frame plus half
  the round trip) and sends its figure. Every 60 updates, a peer ahead by more than the other reckons it is
  behind waits half the difference, so peers see about as many rollbacks each. Bad estimates only cost a wait.

## Layers

- `core::sim::Sim`: a `GameState` and the `Map` it reads; `tick(PlayerInputs)` is one frame. The map is generated
  only there, and only from the seed, round and row, so going back to an earlier state needs nothing from the map.
- `rollback::Timeline`: a `Sim` plus the states and inputs of the last `history` frames. `tick` simulates the next
  frame; `correct_inputs(frame, inputs)` replaces a simulated frame's inputs (frames top - history + 1 to top);
  `replay()` goes back to the state before the earliest corrected frame and re-simulates to the top. This is the
  rollback; nothing else rewinds. The client's local game uses a `Timeline` keeping one frame.
- `rollback::Session`: one peer of an online game, on a `Timeline` keeping `max_prediction` frames. It keeps every
  peer's inputs by frame, builds each frame's `PlayerInputs` from them (predicting no new press where unknown),
  corrects frames as inputs arrive, and does the protocol: acknowledgements, the confirmed frame, the prediction
  limit, time sync, checksums.

## API

```rust
let mut session = Session::new(SessionConfig::new(PeerId(0), roster), start_state, seed, &founders);
// or, joining a session under way: Session::join(SessionConfig::new(PeerId(2), roster), seed)
// Once per game tick:
for bytes in arrived { if let Some(m) = Message::decode(&bytes) { session.receive(&m); } }
session.update(local_input);              // replays if inputs were corrected, then advances a frame (or stalls)
session.drain_outgoing(&mut out);         // (PeerId, Message): encode and send
draw(session.state(), session.map());     // the predicted present
```

- `Roster`: which `PlayerId` each peer's slots (up to 4 local players) drive. The same on every peer.
- `PeerInput`: one peer's input for one frame, an `Input` per slot. A press given while the session can't advance
  is kept for the next frame it does.
- `SessionStats`: frames advanced (and caught up), stalls, waits, rollbacks and their depth, desyncs.
- `lives()`, `is_joined()`, `is_removed()`: who's in the session, as this peer sees it.
- `state_at(frame)`, `drain_confirmed` (frames and checksums as they're confirmed) and `drain_confirmed_inputs`
  (with `record_inputs`: each confirmed frame's `PlayerInputs`, a recording of the game) are for tests and replays.
- `checksum(state)`: FNV-1a of `encode_state` (bincode). `encode_state`/`decode_state` are also for sending a
  joining peer the state to start from.

## Messages

Hand-encoded (`message.rs`), not serde: a version byte, then LEB128 varints (zigzag for signed), frames sent as
differences from the sender's frame, each frame's inputs as one varint of 3 bits per slot (a frame with no
presses is one byte), and the 8 byte checksum only when there is one. Bytes that aren't exactly one message of
this version decode to `None` and are dropped like a lost packet. In a two-peer, two-players-each test run a
message is about 25 bytes with a 1 frame delay and 39 with 8 (bincode's default encoding: 81 to 305).

## The harness

`rollback_harness/` (depends only on `rollback`) plays sessions against each other over a fake network and checks
them against a reference simulation. Everything is deterministic, so a scenario's text reproduces its run exactly.

- **Scenario** (`scenario.rs`): `key = value` lines. Peers and players per peer; how long; one-way `delay_ms`,
  `jitter_ms` (later messages can overtake earlier ones), `loss`, `duplicate`, `outage = at_ms len_ms`,
  `cut = from to at_ms len_ms` (one direction of one link down); `join = peer at_ms` (not in the start state),
  `leave = peer at_ms` (stops dead), `disconnect_timeout_ms`; clocks
  running `drift_ppm` fast or slow, peers starting `start_spread_ms` apart, `freeze = peer at_ms len_ms` (a peer
  stops, then carries on with no catching up); the session's `max_prediction`, `input_delay`, `time_sync`; and
  who presses the buttons: `inputs = bots|random|mixed` (bots think from their own peer's predicted state;
  random players press at `press_rate` a tick and push each other about). `rollback_harness defaults` prints them.
- **Checks** (`run.rs`): every peer records its confirmed inputs (`SessionConfig::record_inputs`); they must be the
  same on every peer, and every confirmed frame's checksum must match the reference (the start state simulated
  with them). Also: no desyncs between peers, no rollback past `history`, each founder confirms at least
  `min_progress` of the slowest founder's updates, joiners get welcomed and keep up, peers that stop (or freeze
  past the timeout) get removed by the coordinator and nobody else does. A mismatch reports the first differing
  lines of the two states. The report also counts the reference's rounds, deaths, pushes, joins and leaves.
- **Commands**: `run [FILE] [key=value ...]`, `soak [runs=N] [key=LO..HI ...]` (each run its own seeds, each range
  drawn per run). A failure (panics included) is written to `tmp/rollback/<name>.scenario`; `run` it to reproduce.
- **Tests**: `tests/scenarios.rs`, one per situation (LAN, internet, a bad connection, four peers pushing, bots,
  input delay, drift with and without time sync, staggered starts, a frozen peer, an outage, all at once,
  determinism; a machine joining, leaving, both while pushing, joining on a bad connection, leaving during a
  partition, frozen past the timeout). Keep a failing soak run there once it's fixed.

```
cargo build --manifest-path rollback_harness/Cargo.toml
rollback_harness/target/debug/rollback_harness run peers=4 players_per_peer=2 inputs=random delay_ms=60
rollback_harness/target/debug/rollback_harness soak runs=200 peers=2..4 delay_ms=0..160 jitter_ms=0..60 loss=0..0.15
rollback_harness/target/debug/rollback_harness soak runs=300 peers=4 "join=2 500..20000" "leave=3 2000..24000" "cut=1 2 1000..20000 0..3000" delay_ms=0..150
cargo test --manifest-path rollback_harness/Cargo.toml
```

Planted bugs it catches: not correcting the first frame of newly arrived inputs (a state diff at frame 4),
acknowledging a frame not yet received (lost for good when a peer starts late or freezes: three scenarios fail),
running one frame past the prediction limit (the timeline panics). Lifecycle: a roster change taking effect a
frame after it's sent (27 of 30 soak runs), a welcome from the predicted state instead of the confirmed one (10
of 30, a state diff on the joiner), the stable frame ignoring peers' reports and a removal reaching back past it
(about half of a soak with a cut link before the leave; `a_machine_leaves_during_a_partition` every time).

It also found a game bug: the winner can hop onto the lobby river after a game, where there's no raft (the
`@FIXME` in `core/src/map/river.rs`).

## Lifecycle

Peer 0 is the **coordinator** (the lobby owner): it decides who's in the session and when frames are final. One
session lasts the life of the lobby; machines come and go inside it.

- **Toads** join and leave inside the simulation: `PlayerInputs::joins`/`leaves`, applied at the start of
  `GameState::simulate`. A joining player gets the free spot nearest the middle of the lobby's start line (y 11);
  one joining mid-round is out until the next round (the rules already did this). A leaving player is removed from
  the round's alive list too, so the round still ends.
- **Roster events** (`RosterEvent`) ride in the coordinator's own inputs, so every peer gets them in order and they
  never change: `AddPeer(N, from J)` and `RemovePeer(X, inputs until L, players leave at J)`. Each takes effect
  `max_prediction + ROSTER_LEAD_FRAMES` (30) after the frame it's in: no peer can simulate that far without the
  coordinator's input for that frame, so nobody ever simulates a frame with the wrong roster. `PeerLife` is the
  result per peer (from, until, join and leave frames); `frame_player_inputs` builds a frame's `PlayerInputs` from
  it (inactive peers count as known and pressing nothing; their players join and leave on cue).
- **Joining**: the new machine (`Session::join`) sends `Hello` to the coordinator until it gets a `Welcome`: the
  roster, a confirmed state, and every peer's inputs since. It starts there and catches up (several frames an
  update while every other peer is ahead). Other peers start sending to it once it acknowledges them. Nobody stalls.
- **Leaving**: the coordinator removes a peer it hasn't heard from for `disconnect_timeout` (180 updates, 3s); the
  others stall meanwhile (their prediction limit). A non-coordinator that stops hearing from the coordinator for
  as long gives up (`is_removed`): the coordinator left, or removed it.
- **Why "stable"**: removing X sets L, the last frame of X's that counts. Every peer must have X's inputs to L
  (nobody relays them) and no peer may have confirmed a frame past L (it would change). Every peer reports how far
  it has everyone's inputs (`Inputs::received`); the coordinator's stable frame is the least of those, and it's
  announced; peers confirm no further than it; and L is the least report of X's inputs, which is never below it.
  This costs some confirmation lag (about three one-way trips), hence `history`.
- A roster event can't wait for the coordinator to advance (the peer being removed may be what's stalling it), so
  a stalled coordinator writes it in an input ahead of its simulation.

## In the game (`--net`)

`windows/src/net_game.rs`: a `Session` over a non-blocking UDP socket, one per window. `Client::tick` gives it
this window's player's input (the device's usual buffering, or a bot) and shows `session.state()` in the client's
timeline (`Timeline::show_state`), which everything draws from; players in the state without an entity get one
(skin by id). Every peer is in from the start with one player, straight into a round.

```
roadtoads --net 0                      # window A, the coordinator, arrows
roadtoads --net 1 --net-device pad0    # window B
roadtoads --net 1 --net-bot --net-delay-ms 60 --net-jitter-ms 20 --net-loss 0.02
```

- The keyboard only reaches the focused window; gamepads reach both. One person can play window A on the
  keyboard against `--net-bot` in window B.
- `--net-delay-ms`, `--net-jitter-ms`, `--net-loss` fake a slower network on what that window sends (each way, so
  set them in both windows). An outside tool works too if it can affect loopback traffic.
- The console (backtick, or on screen with `--debug`) and the terminal get `net: connected to peer N`, a status
  line every two seconds (frame, confirmed frame, round trip per peer, rollbacks, stalls, message size) and
  `net: DESYNC` if peers' checksums of a confirmed frame ever differ.

## Not done yet

- Coordinator migration: if peer 0 leaves, the session ends for everyone. Steam lobbies hand ownership on; a new
  coordinator would need the stable-frame reports and to carry on the roster.
- Rejoining with the same peer id after being removed.
- Steam networking (UDP between windows works, below). Peer ids are lobby slots.
- In the game: joining a networked game from the lobby (it starts straight into a round with a fixed roster),
  pausing (a paused window stalls everyone), skins (client-only: by player id for now), and what effects do when a
  rollback undoes what they showed (a death that didn't happen still played its animation).
- Feel: a disconnect stalls everyone for the timeout (3s); maybe shorter, or a "waiting for..." message.
