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
- A frame is **committed** once every peer's inputs for it are known, and **confirmed** once it can never change:
  committed, and not past the coordinator's announced **stable** frame (see Lifecycle). Confirmed frames are
  checksummed (`checksum`, FNV of the bincode encoding of the `GameState`) and peers compare them.
- A session never runs more than `max_prediction` (8) frames past its committed frame, or `history` (72) past its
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
- `rollback::NetPeer`: a machine of an online game as the game runs it (the window's `NetGame`, the harness's
  peers): a `Session`, its players' joins and presses by player id (`PlayerInputs`, as the input controller makes
  them), the players gone, and which state to read for what (`committed`, `predicted`, `view`). Bytes in and out.

## API

```rust
let mut session = Session::new(SessionConfig::new(PeerId(0), peer_count), start_state, seed, &founders);
// or, joining a session under way: Session::join(SessionConfig::new(PeerId(2), peer_count), seed)
// Once per game tick:
for bytes in arrived { if let Some(m) = Message::decode(&bytes) { session.receive(&m); } }
session.update(local_input);              // replays if inputs were corrected, then advances a frame (or stalls)
session.drain_outgoing(&mut out);         // (PeerId, Message): encode and send
draw(session.state(), session.map());     // the predicted present
```

- Player ids are owners: peer `p`'s slot `s` (up to `MAX_LOCAL_PLAYERS`, 8, local players) drives
  `player_id(p, s)` = `p * 8 + s` (`peer_of` goes back), so no table is needed (core never unpacks it; it holds at
  most `MAX_PLAYERS`, 8, in stable buckets, `core/src/player_id_map.rs`). A machine joins the session without
  players; its players join the game one by one by asking (`PeerInput::join`): the join rides in the slot's 3
  bits of the input encoding (codes 5 and 6, as a bot), so a joining slot presses nothing that frame, and core
  decides (`docs/players-plan.md`). `Session::join_frame(slot)`: the frame a slot's latest join went in, so the game
  knows when its outcome is final (that frame committed: the player's in, or the game was full). A machine leaving
  takes all its players with it.
- `PeerInput`: one peer's input for one frame, an `Input` per slot. A press given while the session can't advance
  is kept for the next frame it does.
- `SessionStats`: frames advanced (and caught up), stalls, waits, rollbacks and their depth, desyncs.
- `lives()`, `is_joined()`, `is_removed()`: who's in the session, as this peer sees it.
- `state_at(frame)`, and for tests and the harness only, with `record_for_tests` (off in the game, so nothing grows)
  `drain_confirmed_for_tests` (frames and checksums as they're confirmed) and `drain_confirmed_inputs_for_tests`
  (each confirmed frame's `PlayerInputs`, a recording
  of the game), are for tests and replays.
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
  `leave = peer at_ms` (stops dead), either of them also as `peer phase ms_after` (at that long after the
  coordinator's committed state first gets to a phase: `lobby` (back after a game), `warmup`, `round`, `cooldown`,
  `winner`, `all_left`), `disconnect_timeout_ms`; clocks
  running `drift_ppm` fast or slow, peers starting `start_spread_ms` apart, `freeze = peer at_ms len_ms` (a peer
  stops, then carries on with no catching up); the session's `max_prediction`, `input_delay`, `time_sync`; and
  who presses the buttons: `inputs = bots|random|mixed` (bots think from their own peer's predicted state;
  random players press at `press_rate` a tick and push each other about). The game: `lobby = true` starts in the
  lobby, where everyone has to board the raft (otherwise straight into a round), and `wins` round wins end the game
  (`wins = 1` gets to the winner screen quickly). Outside rounds every player, bot or not, walks to the raft and
  boards it, a press now and then a random direction instead (`lobby_wander`: they drown, and are out of the
  game), on the raft hops off now and then (`raft_wander` a tick), and on the end screens presses at random (the
  winner walks the lobby). `rejoin_ms`: a player out of the game (drowned, or turned away when it was full) asks to
  join again this long after it last asked. More players than the game takes (8) is allowed: the rest are turned
  away. `rollback_harness defaults` prints them.
- **Checks** (`run.rs`): every peer records its confirmed inputs (`SessionConfig::record_for_tests`); they must be the
  same on every peer, and every confirmed frame's checksum must match the reference (the start state simulated
  with them). Also: no desyncs between peers, no rollback past `history`, each founder confirms at least
  `min_progress` of the slowest founder's updates, joiners get welcomed and keep up, peers that stop (or freeze
  past the timeout) get removed by the coordinator and nobody else does (but a peer silent about as long as the
  timeout, within the jitter: `may_go`), committed frames don't change and every peer's committed reactions see
  the reference's events (both unless a peer was removed, which can change committed frames), and each peer's
  `NetPeer` never lets a player it reported gone back into the game without asking again, and has every join in
  or turned away in time (`Driver::check`). A mismatch reports
  the first differing lines of the two states. The report also counts the reference's rounds, deaths, pushes,
  joins and leaves, games won, returns to the lobby, lobby drownings, outfit switches, joins turned away, and
  joins and leaves by the phase they happened in (`joins_in`, `leaves_in`: tests assert a case came up).
- **Commands**: `run [FILE] [key=value ...]`, `soak [runs=N] [name=NAME] [key=LO..HI ...]` (each run its own seeds,
  each range drawn per run, `net_seed` and `map_seed` too). A failure (panics included) is written to
  `tmp/rollback/<name>.scenario` (`NAME_N`, or `soak_N`: name soaks run side by side); `run` it to reproduce.
- **Tests**: `tests/scenarios.rs`, one per situation (LAN, internet, a bad connection, four peers pushing, bots,
  input delay, drift with and without time sync, staggered starts, a frozen peer, an outage, all at once,
  determinism; a machine joining, leaving, both while pushing, joining on a bad connection, leaving during a
  partition, frozen past the timeout; the lobby: games and back, a crowded lobby (drowning, rejoining), more
  players than fit, a machine joining and leaving mid-lobby, in the lobby after a game, on the winner screen
  (also on a bad connection), and everyone else leaving mid-round then a machine joining). Keep a failing soak
  run there once it's fixed.

```
cargo build --manifest-path rollback_harness/Cargo.toml
rollback_harness/target/debug/rollback_harness run peers=4 players_per_peer=2 inputs=random delay_ms=60
rollback_harness/target/debug/rollback_harness soak runs=200 peers=2..4 delay_ms=0..160 jitter_ms=0..60 loss=0..0.15
rollback_harness/target/debug/rollback_harness soak runs=300 peers=4 "join=2 500..20000" "leave=3 2000..24000" "cut=1 2 1000..20000 0..3000" delay_ms=0..150
rollback_harness/target/debug/rollback_harness soak runs=250 name=winner lobby=true wins=1 seconds=80 rejoin_ms=300..3000 peers=4 players_per_peer=1..3 inputs=random "join=2 winner 0..2800" "leave=3 winner 0..2800" delay_ms=0..150 disconnect_timeout_ms=500..2000
cargo test --manifest-path rollback_harness/Cargo.toml
```

The debug build is the one to soak with: the session's `debug_assert!`s are on, and the simulation is optimised
anyway (`[profile.dev.package.*]`). A 90 second run takes about a second.

Planted bugs it catches: not correcting the first frame of newly arrived inputs (a state diff at frame 4),
acknowledging a frame not yet received (lost for good when a peer starts late or freezes: three scenarios fail),
running one frame past the prediction limit (the timeline panics). Lifecycle: a roster change taking effect a
frame after it's sent (27 of 30 soak runs), a welcome from the predicted state instead of the confirmed one (10
of 30, a state diff on the joiner), the stable frame ignoring peers' reports and a removal reaching back past it
(about half of a soak with a cut link before the leave; `a_machine_leaves_during_a_partition` every time).

It also found game bugs: the winner can hop onto the lobby river after a game, where there's no raft (the
`@FIXME` in `core/src/map/river.rs`); with the lobby in it, a full game panicked when a player left
mid-game and another joined (the leaver's wins stayed in the round's win counts, so the newcomer didn't fit:
`remove_player` drops them now), and a machine joining just after everyone else left mid-round read map rows it
had never generated (`EndAllLeft` left players where they were in the round, a log of round 1 on the lobby's map;
they go back to the lobby's line now, as for the winner screen). Both are in `core/src/crossy_ruleset/tests.rs`
and the harness's tests.

## Lifecycle

Peer 0 is the **coordinator** (the lobby owner): it decides who's in the session and when frames are final. One
session lasts the life of the lobby; machines come and go inside it.

- **Toads** join and leave inside the simulation: `PlayerInputs::joins`/`leaves`, applied at the start of
  `GameState::simulate`. A joining player gets the free spot nearest the middle of the lobby's start line (y 11);
  one joining mid-round waits (`PlayState::Waiting`) for the next lineup. A leaving player takes everything about
  them with them (their `PlayerState`: play, wins), so the round still ends.
- **Roster events** (`RosterEvent`) ride in the coordinator's own inputs, so every peer gets them in order and they
  never change: `AddPeer(N, from J)` and `RemovePeer(X, inputs until L, players leave at J)`. Each takes effect
  `max_prediction + ROSTER_LEAD_FRAMES` (30) after the frame it's in: no peer can simulate that far without the
  coordinator's input for that frame, so nobody ever simulates a frame with the wrong roster. `PeerLife` is the
  result per peer (from, until, join and leave frames); `frame_player_inputs` builds a frame's `PlayerInputs` from
  it (inactive peers count as known and pressing nothing; their players join and leave on cue).
- **Joining**: the new machine (`Session::join`) sends `Hello` to the coordinator until it gets a `Welcome`: the
  roster, a confirmed state, and every peer's inputs since. It starts there and catches up (several frames an
  update while every other peer is ahead). Other peers start sending to it once it acknowledges them. Nobody stalls.
- **Leaving**: the coordinator removes a peer it hasn't heard from for `disconnect_timeout` (300 updates, 5s: the game's, and the harness's default); the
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

`windows/src/net_game.rs`: a `Session` over a non-blocking UDP socket, one per window. Peer 0 (the coordinator)
starts the session and every other window joins it (`Session::join`: hello until welcomed, then catching up), as
machines will join a Steam lobby, so windows can start in any order and a window isn't in the session (and can't
time out) until it's said hello; a press before the welcome joins once it's come (`NetPeer` holds it). Every window
starts in the lobby with nobody in it; players join by pressing, as in a local game, up to 8 a window and 8 in all
(`--net-device` limits a window to one device: pads reach every window on the PC). `--net-round` (in every
window) goes straight into a round once enough have joined instead: bots can't board the lobby's raft yet, so
`--net-bot` and the loopback need it. `Client::tick` gives the session this window's players' inputs and joins
(the input controller's, on this peer's slots). What a machine does with its session is `crossy_rollback::NetPeer`
(`rollback/src/net_peer.rs`), which the harness's peers are too, so its soaks run it: it sends nothing for a slot
whose join isn't committed yet (it would move a player nobody's drawing), and reports the slots whose join was
turned away or whose player is gone, so their devices are free (a join waits for the slot's join frame to change,
so one asked again while the session's stalled isn't taken as done: found by the harness); it also has the
committed, predicted and view states. `NetGame` adds the socket or loopback, the fake lag, `net_outcomes`, and the
status lines; nothing about drawing is in `NetPeer`. Players are drawn from the committed state (they appear once
their join is committed); "one of mine" is `peer_of(id)` (hop drawing, speculative reactions). While a window's
pause menu is open its session keeps going (its players standing still), so it doesn't stall the others.

```
scripts\net_bot.bat                    # one window: you on the arrows, against a bot in this process (loopback)
scripts\net_bot.bat --net-delay-ms 60 --net-jitter-ms 20
scripts\net_local.bat                  # both windows: you on the arrows in 0, a bot in 1 (--net-round)
scripts\net_local.bat pad              # window 1 on gamepad 0 (two people), from the lobby
scripts\net_local.bat bot --net-delay-ms 60 --net-jitter-ms 20 --net-loss 0.02
roadtoads --net 0 --net-device arrows  # or by hand: window A, the coordinator, the keys
roadtoads --net 1 --net-device pad0    # window B, pad 0
```

- `--net-loopback` (`scripts\net_bot.bat`): one window, the other peers bots in their own sessions in the same
  process (`windows/src/net_loopback.rs`), linked by queues of encoded messages instead of the socket (only
  `NetGame::receive` and `send_now` know). Everything to and from them goes through the window's fake conditions,
  so it plays like another machine on that link. Every peer updates once a tick, in step: nothing reads a clock, so
  a loopback game plays out the same at any speed (what it leaves out is a real socket and drift).
- The keyboard only reaches the focused window; gamepads reach both. One person can play window A on the
  keyboard against `--net-bot` in window B.
- Fake network conditions act on both directions of the window they're set in, so one window sets the whole
  link: `--net-delay-ms`, `--net-jitter-ms`, `--net-loss` at launch (net_local.bat gives extra arguments to window
  0 only), or live in the console (backtick):
  - `net`: how it's going (frames, round trip, rollbacks, stalls, conditions, presentation) and the commands.
  - `net_lag <ms> [jitter ms] [loss %]` (jitter defaults to a quarter of the delay), `net_lag off`; F3 steps
    through 0, 30, 60, 100 and 150ms.
  - `net_outage [seconds]`: lose everything both ways for a while (2s by default): stalls, and past the
    disconnect timeout (5s) the end of the session.
  - `net_stop <peer> [seconds]` (loopback): one of the bots' machines stops dead after a while, as if it crashed;
    the others wait the disconnect timeout, then it's removed.
  - `net_bot on|off`: a bot or this window's device drives its player (one person can watch, then play).
  - `net_outcomes committed|predicted`, `net_hops constant|smooth|raw`: the presentation choices below, live.
  - `--net-input-delay <frames>` (launch only): this window's presses apply that many frames later.
  An outside tool works too if it can affect loopback traffic.
- A status line at the top of each window (F2 hides it; it's in `--screenshot` captures): the round trip to each
  peer, rollbacks and their mean depth in frames, stalls, `waiting for peer N`, `SESSION OVER`, `DESYNC`. The
  console (backtick, or on screen with `--debug`) and the terminal get `net: connected to peer N`, a fuller status
  line every two seconds, `net: DESYNC` if peers' checksums of a confirmed frame ever differ, and `net: a rollback
  undid PlayerId(n)'s death` if one does.
- Presentation under rollback (`player_local.rs`, `net_game.rs`). The rule: **movement is shown predicted,
  outcomes only once they're committed** (`Client::view`, `Client::committed`). Positions come from the predicted
  present, so a window's own presses show at once. The rules state (who's alive, a round ending and its winner announcement,
  the game won, the next countdown) comes from the committed frame, the last with every input, which can't change
  but for a peer being removed. Shown as predicted, a toad in a car's path before we hear it hopped away dies
  and comes back, and the round it was ending flashes its winner up and goes on: with two players, 2-3 times a
  minute at 45-80ms ("round ends undone" below; in two windows of bots at 50ms, 2 in 90s against 0). From the
  committed frame they're about one one-way trip late (3 frames at 50ms). `--net-predicted-outcomes` (or
  `net_outcomes predicted`) shows them as predicted, to compare. The client logs `net: a rollback undid the end
  of round N` and `net: a rollback undid PlayerId(n)'s death` when either happens. The harness checks the rule's
  premise in every run: a committed frame's state must be the same when it's confirmed ("committed frames that
  changed", a failure unless someone left).
  - A death a rollback undoes anyway (predicted outcomes) is taken back: the player reappears and its corpse goes.
    Before, the player stayed invisible for the round.
  - Other windows' players' hops arrive a one-way trip late (5/7 of the way through at 80ms). How they're drawn
    (`windows/src/hop_drawing.rs`, `--net-hops` or `net_hops`):
    - `constant` (the default): one rule for every player. A hop first seen `s` of the way through is drawn from
      `min(s, 1/2)` to its end at a steady speed, on screen for exactly its length from when it's seen. Past
      halfway a player counts as on the target (`MovingState::past_halfway`: `push` pushes them from it, a player
      hopping in behind isn't blocked), so the second half can be drawn late, even after the simulation has landed
      them, without misdrawing anything a push depends on; before halfway the drawn hop trails the simulation by
      at most `(1/2 - s) s`, 1/16 of a tile. (It was first built with the first half in step and only the second
      half slowed; the steady speed drops the visible slowdown at halfway for that 1/16 of a tile.) A hop seen at
      its start (this window's own) is drawn exactly as simulated. Every move is drawn as a hop: one the
      simulation made entirely between two frames seen (a hop seen 8 or more frames late, a push 6, both common at
      60-100ms) is drawn as a hop seen once it was over, and moves made while a hop's still being drawn queue
      behind it (`ConstantHop::path`). Only a move further than a hop and a half (a new round's start line)
      jumps. Costs: a jump of up to half a tile when a late hop is first seen, and the drawn landing trails the
      simulation's by however late it was seen. A next hop from where the drawn one lands waits for it; a rollback
      that changes the hop draws the new one from where the player is drawn; one that undoes it is drawn going back.
      Drawn hops move on with the simulation's frames, so they wait while a session stalls. Checked by
      `no_move_is_drawn_without_a_hop` (and `_with_jitter`) in `windows/src/hop_drawing/tests.rs`: hops, pushes,
      back to back and with gaps, 0 to 10 frames late, with jitter, never a drawn step over half a tile plus a
      tick's movement (before: a whole tile, 85 of the jittered cases). In two bot windows at 80ms with jitter and
      loss, drawn jumps of over 3/4 of a tile during rounds: dozens before, none after. @Incomplete: on and off
      logs the drawn start drifts with the target.
    - Facing: a toad turns (`x_flip`) when a press is read on this machine (`PlayerLocal::update_inputs`), so other
      windows' toads never turned. Now a player's own sideways hop also turns them as its drawing starts
      (`ConstantHop::facing`; in a local game as the hop starts): pushes, hops straight up or down, and going back
      after an undone hop don't. Only as a hop starts, so a press the other way mid-hop isn't turned back. Local
      games' captures unchanged.
    - `smooth`: other windows' late hops from where the player was to the target over the ticks left (at 100ms
      a one-tick hop).
    - `raw`: as simulated, jumping in partway.

    Two bot windows, release build, jitter a quarter of the delay, remote hops' drawn length in frames (a local
    hop is 8, with its landing frame): `constant` 8 at 30, 60 and 100ms, a first-frame jump of at most half a tile;
    `smooth` 1-4 at 60ms, 1-2 at 100ms; `raw` 2-4 at 60ms, 1 at 100ms (a whole tile's jump).
- `windows/tests/functional/test_net.py` plays the `net_loopback` scene (`start net`: a loopback game in test mode,
  hidden and 16 ticks a frame, deterministic; the JSON's `net` has the session's numbers), plain and at 60ms+20
  jitter with 3% loss, and checks it connects, keeps up, measures a sensible round trip, rolls back and never
  desyncs; about 15 seconds. With `RT_NET=1` it also runs two real windows over UDP, in real time (about 35
  seconds).

## What a player would see, by delay

The harness counts, at every rollback, what changed about the players between the frame shown and the corrected
frame (`SeenCorrections`); `scripts/rollback_sweep.py` runs it at a range of delays. Per peer per minute, two
minute runs, three seeds, jitter a quarter of the delay, 1% loss. "Frames late" is the mean rollback: how far into
a remote hop it is when it's first seen (a hop is 7 frames). "Own moved": this peer's own player corrected
(pushed by someone it didn't know had moved). Deaths and round ends are the predicted state's: what a client
showing outcomes as predicted would get wrong; the client shows them once committed (above), so it shows none.

```
Per peer per minute, 120s runs x 3 seeds, jitter = delay / 4, 1% loss.

bots (peers=2 inputs=bots)
| one-way delay | frames late (mean rollback) | seen corrections | others moved | own moved | deaths appeared | deaths undone | round ends undone | stalled updates |
|---|---|---|---|---|---|---|---|---|
| 0 ms | 1.0 | 118.6 | 118.6 | 0.00 | 0.00 | 0.17 | 0.17 | 0 |
| 15 ms | 1.4 | 240.3 | 240.3 | 0.08 | 0.00 | 0.75 | 0.75 | 0 |
| 30 ms | 2.5 | 250.2 | 250.2 | 0.33 | 0.00 | 1.92 | 1.92 | 0 |
| 45 ms | 3.5 | 250.1 | 250.1 | 0.50 | 0.00 | 2.50 | 2.33 | 0 |
| 60 ms | 4.5 | 250.0 | 250.0 | 0.42 | 0.00 | 3.25 | 3.08 | 0 |
| 80 ms | 5.8 | 263.6 | 263.6 | 1.08 | 0.00 | 2.67 | 2.58 | 0 |
| 100 ms | 7.3 | 267.5 | 267.5 | 1.75 | 0.00 | 3.00 | 2.83 | 22 |
| 150 ms | 7.6 | 180.8 | 180.8 | 1.00 | 0.08 | 2.50 | 2.42 | 983 |

crowd (peers=4 inputs=random press_rate=0.12)
| one-way delay | frames late (mean rollback) | seen corrections | others moved | own moved | deaths appeared | deaths undone | round ends undone | stalled updates |
|---|---|---|---|---|---|---|---|---|
| 0 ms | 1.0 | 193.2 | 206.5 | 4.71 | 1.54 | 0.00 | 0.00 | 0 |
| 15 ms | 1.5 | 366.4 | 401.0 | 8.46 | 2.71 | 0.00 | 0.00 | 0 |
| 30 ms | 2.6 | 365.9 | 400.1 | 8.42 | 2.92 | 0.08 | 0.04 | 0 |
| 45 ms | 3.6 | 365.6 | 399.4 | 8.62 | 3.00 | 0.25 | 0.12 | 0 |
| 60 ms | 4.6 | 364.8 | 399.1 | 8.67 | 2.79 | 0.29 | 0.12 | 0 |
| 80 ms | 5.9 | 363.7 | 399.0 | 9.29 | 3.00 | 0.29 | 0.12 | 0 |
| 100 ms | 7.2 | 359.7 | 391.0 | 8.67 | 2.12 | 0.88 | 0.33 | 89 |
| 150 ms | 7.6 | 307.4 | 328.8 | 6.92 | 2.29 | 1.25 | 0.12 | 1096 |
```

- A remote hop is always seen late: at 60ms about 4.5 frames (two thirds through), at 100ms 7 (finished: a jump of a
  whole tile, which the hop smoothing turns into a quick hop).
- At 100ms one way the 8 frame prediction limit starts to stall; at 150ms it stalls a third of the time.
- Being pushed by someone you didn't see move is about the same at any delay (it's how often people push you); the
  delay sets how far the correction moves you.

The decisions this leaves open are in `docs/next-steps.md`, "Online play (rollback): decisions needed".

## Not done yet

- Coordinator migration: if peer 0 leaves, the session ends for everyone. Steam lobbies hand ownership on; a new
  coordinator would need the stable-frame reports and to carry on the roster.
- Rejoining with the same peer id after being removed.
- Steam peer to peer networking (decided; UDP between windows works, below). Peer ids are lobby slots. The plan:
  `docs/online-status.md`, "Next steps".
- In the game: pausing (a paused window's players stand still), outfit switchers (client-only: step 4 of
  `docs/players-plan.md`), bots boarding the lobby's raft, and what effects do when a rollback undoes what they
  showed (a death that didn't happen still played its animation).
- Feel: a disconnect stalls everyone for the timeout (5s; the status line says `waiting for peer N`); a "waiting
  for..." message on screen.
