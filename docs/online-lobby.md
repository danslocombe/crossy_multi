# Online lobby: promote to host and join live sessions

Status: the plan, since built over UDP. `docs/online-lobby-progress.md` says how it works now and what's left. Reviewed independently twice;
the blockers found (peer-ID reuse/incarnation, leave/disband reliability, unrealiable handshake/
endpoint exchange, join-after-Welcome install and reaction catch-up, host promotion drawing state,
capacity/checksum differences, async join tick placement, static `--net` compatibility) are
incorporated below.

## Goal

Let a running game instance become (or join) a multiplayer session without restarting:

- **Host:** promote the current local `Game` state to a networked session at its current frame. The host
  keeps playing the same lobby/round without a scene reset, and other players can join afterwards.
- **Join:** a running instance (local, on the title/lobby, or in another game) connects to a host,
  receives its session state, replaces its local game with it, and follows into the session. With Steam,
  "Right click -> Join game" invokes this join path with the host's Steam endpoint.

First built for localhost/LAN UDP with console commands; the same handshake, host promotion and join
lifecycle are used later by a Steam lobby/transport.

## Scope and non-goals

In scope:
- Hosting from whatever `GameState` the local game is in, at its current frame.
- Runtime hosting, joining and leaving (console commands first, then Steam UI/lobby).
- Dynamic peer ID assignment, reuse after leave, and transport endpoints on UDP.
- A reusable client promote/join/leave lifecycle, independent of launch-time `--net`.
- Tests for nonzero-start sessions, late joiners, leave/rejoin, lossy handshakes and client phases.

Out of scope / assumptions:
- Custom map mutations and dev config changes are dev-only and never occur on networked production
  clients. Normal maps are deterministic from the map seed. Note `RulesState.config` is inside
  `GameState`, so a dev-promoted host would carry dev config into a session; production clients use
  defaults and this is not supported/tested. Custom arena layout is not supported online.
- Changing the deterministic core simulation or its state encoding.
- Steam transport implementation itself (later; the design leaves a transport seam).
- Host migration: losing the coordinator still ends the session and falls back to a local lobby.

## What already exists

Do not rebuild these:

- `rollback::Session` / `NetPeer` support a machine joining a session under way: `Hello` ->
  coordinator queues an `AddPeer` roster event -> `Welcome` with a confirmed state
  (`encode_state(GameState)`) and every input since the confirmed frame -> joiner catches up.
- `Welcome` already sends the full `GameState`: `frame_id`, `player_states`, and `rules_state`
  (round id, phase, timers, winner state, screen scroll, etc.). Only `seed`, peer ID/incarnation and
  session profile metadata are outside it.
- Starting a session from a state at a nonzero frame is supported by `Session::new` and `Timeline::new`
  (`start = state.frame_id`, founder `PeerLife` starts at `start + 1`, committed/confirmed/stable start
  at `start`). `Timeline` already has a nonzero-start test, but promotion-specific checks/tests are
  listed below and must be done before relying on it.
- Local players already use peer 0's slots (`player_id(PeerId(0), slot)`), the same convention as the
  coordinator in a networked session. Host players do not need remapping.
- Core already handles players joining by asking (`PlayerInputs::joins`); mid-round joiners wait for
  the next lineup, lobby joiners appear immediately.
- `Game` abstracts `local: Timeline` vs `net: Option<NetGame>`; `Client::view/committed/map` read
  through it. `ReactionCursor` supports starting reactions after an arbitrary frame.
- `windows/src/net_game.rs` has the NetGame loop, fake lag, status lines and a `Link` enum for UDP vs
  in-process loopback. Console commands `net`, `net_lag`, `net_outage`, `net_stop`, `net_bot`,
  `net_device` exist.

## Design

### 1. Host promotes the current local game

The host takes its current local state and seed and creates a networked session starting at that exact
state and frame `N`:

```text
state  = game.local.top_state().clone()
seed   = game.local.map().get_seed() // u32; same seed for Map::exact_seed
config = SessionConfig::new(PeerId(0), MAX_PEERS) // fixed capacity, see below
peer   = NetPeer::new(config, state, seed, &[COORDINATOR])
```

`GameState` is self-contained; the local timeline's history is not needed (local history is 1 frame;
the network timeline starts fresh at `N` with `config.history`). Normal maps are recreated
deterministically from `seed` by `Map::exact_seed(seed)`.

Host specifics:
- `MAX_PEERS` (4) is the session capacity so peers can join later without changing the rollback
  `peer_count` format. `MAX_PLAYERS` in core is 8, so 4 peers is enough for the game. Peer IDs are
  `0..MAX_PEERS-1`; peer 0 is the host/coordinator. Peer-ID reuse is a required rollback workstream
  (section 3) so capacity limits *present* guests, not joiners over the session lifetime.
- Host remains `PeerId(0)` / coordinator; existing local players are its slots and keep their IDs,
  skins, bindings and bots. Assert all present players are peer-0 slots.
- Host keeps its existing `SceneState`, reactions, `BigTextController`, camera, visual effects and
  player entities: the scene key and committed frame are unchanged. Do **not** call the fresh-client
  install/reset path for the host.
- Existing `PlayerLocal` entities need `constant_hops = true` and a valid/reset `ConstantHop` state
  (they were created locally with `constant_hops = false`; network drawing uses constant-length hops).
- Clear `title_screen`, `t_leave_title_screen` and `pause` if present; the underlying game state is
  promoted and the title overlay is presentation only. Promotion happens between ticks.
- `Game.local` remains unused while `Game.net` is `Some`, but functions reading it directly (e.g.
  `do_game_config`) must read the committed state while online. `goto_loby_seed` currently clones
  `GameConfig` from the stale local timeline on leave; the leave path must not inherit stale host/dev
  config.
- Config in `GameState` (`RulesState.config`) travels with the state; production defaults assumed.

### 2. Join: pre-session handshake, then the existing Session flow

The rollback `Welcome` cannot assign a peer ID/seed/profile by itself:
- `Session::join(config, seed)` needs the joiner's `PeerId`, `peer_count` and `seed` before it can
  receive a Welcome.
- `Session::receive_welcome` checks `welcome.to == config.local_peer`,
  `welcome.inputs.len() == config.peer_count`, `welcome.lives[local].from != NEVER/0`, and input-list
  sizes.
- `Hello { from }` also requires the joiner to already know its peer ID.
- `SessionConfig` also carries protocol parameters that must match on every peer: `max_prediction`,
  `input_delay`, `checksum_interval`, `history`, `time_sync`, `disconnect_timeout`.

Add a transport-level pre-session handshake above `crossy_rollback::Message`. The rollback wire format
*does* change for peer incarnations (section 3), so bump `Message::VERSION` and update its tests; the
transport envelope still needs its own distinct tag/version so control frames cannot collide with
rollback frames.

```text
Guest -> Host:
    JoinRequest { protocol_version, client_nonce }

Host -> Guest:
    JoinAccept { protocol_version, peer_id, incarnation, session_profile, seed,
                 peers: [(PeerId, Endpoint)] }
    JoinReject { reason }   // full, version mismatch, disbanding, busy, etc.

Host -> present peers:
    PeerTable { revision, peers: [(PeerId, Endpoint)] }
    SessionClosed { reason }
Guest -> Host:
    Leave { peer_id, incarnation }

Control reliability:
    every control message has seq; receiver sends ControlAck { seq };
    senders resend until acked or timeout, and ignore duplicate seq.
```

- **Assignment and reliability:** `peer_id` is a free slot in `1..=MAX_PEERS-1`. The host keys pending
  assignments by the source endpoint (UDP) or Steam identity and records `client_nonce`; a resent
  `JoinRequest` from the same endpoint/nonce returns the **same** `JoinAccept`, not a new slot.
  Reservation expires after a handshake timeout; stale Hello/Inputs from an expired assignment are
  ignored/rejected. If full/busy reply `JoinReject` (client may retry if busy). Duplicate requests from
  an already-connected peer return the same assignment. `incarnation` is assigned with the peer ID
  here and passed into `SessionConfig`/`Hello`; the coordinator uses the same incarnation in
  `AddPeer`. A slot is free only after its previous incarnation has been removed (not merely after
  `Leave` is queued); a fast rejoin while the slot is still present gets another free slot or a
  `JoinReject busy`/retry, or the host queues the pending add behind the scheduled removal — not a
  second live incarnation in the same slot.
- **Session profile:** `session_profile` carries the protocol-relevant `SessionConfig` fields
  (`peer_count`, `max_prediction`, `input_delay`, `checksum_interval`, `history`, `time_sync`,
  `disconnect_timeout`) or a versioned fixed profile ID; the joiner validates and uses the same
  values for its `SessionConfig`. `record_for_tests` is excluded/forced false on the wire.
- **Endpoints (UDP transport):** `Endpoint` is the transport address; for localhost/LAN, the host
  learns the guest's source address from the datagram. `JoinAccept.peers` includes the host and all
  present peers; existing peers receive `PeerTable` revisions on additions/removals. `PeerTable` is
  acknowledged/resend until acked (ControlAck above), so a lost update cannot leave peers unable to
  route inputs. Peers ignore rollback packets from addresses not in their current table; validate
  endpoint <-> peer ID on receive; a `Hello`/Inputs from an unexpected endpoint is dropped. On removal,
  remove the endpoint from the table and distribute a new revision. Scope is localhost/LAN UDP; the
  host advertises a reachable address (explicit advertised address or printed LAN IP), never
  `0.0.0.0` for remote peers. NAT traversal is Steam's job.
- After `JoinAccept`:
  1. Guest creates `SessionConfig` from `session_profile` with `local_peer = peer_id` and the assigned
     incarnation, and `NetPeer::join(config, seed)`.
  2. Sends normal rollback `Hello` (including incarnation) to the host.
  3. Receives `Welcome` (full `GameState` + life history + inputs since), catches up.
  4. **Only after `Welcome`** installs the networked game via the fresh-session path (section 4).
- Handshake is asynchronous/non-blocking with a client connection state and timeout. If the host
  disappears before `Welcome`, the guest times out and clears the pending connection instead of
  waiting forever; if the host's reservation expires while Hello/Welcome is in flight, the guest gets
  `JoinReject`/timeout and stops retrying Hello. Failed Welcome decode/validation is reported and
  times out. `-c "net_join ..."` starts the pending connection before the first tick; it is ticked even
  while on the title screen or paused (see section 4).

### 3. Peer incarnations, reuse, and leave/disband (rollback workstream)

These are prerequisites for a frictionless lobby, not just transport details.

**Concrete incarnation model:**
- Add an incarnation/generation number per peer (`u8`/`u32`, monotonic per peer slot) to the peer's
  identity in rollback messages (`Hello`, `Inputs`, `Welcome`), roster events (`AddPeer`, `RemovePeer`)
  and local session config. `PeerId` stays the u8 owner used by `player_id`/`peer_of`; the incarnation
  distinguishes a reused slot.
- Replace one `PeerLife` per slot with per-slot life history: `lives: [Vec<PeerLife>; MAX_PEERS]` (or a
  bounded small array), where each `PeerLife` carries `incarnation`, `from`, `until`, `leave_frame`.
  Add a frame-aware lookup `life_at(slot, frame)` and use it in `frame_player_inputs`, replay,
  `prepare_welcome`, and any frame-relative check. Old intervals must be kept while a frame that needs
  them can still be replayed/queried (at least through the timeline history / roster lead window, and
  encoded in `Welcome` when the welcome state can precede a removal/new-add frame). Define pruning
  rules so history stays bounded.
- Session/NetPeer API compatibility: keep a `current_lives()`/`lives()` view over the latest/current
  incarnation for existing status/test callers, and add frame-aware access where needed. Add
  `Session::request_remove(peer)` / `NetPeer::request_remove(peer)` (coordinator only): guards duplicate
  removals/not-present peers/removal while `adding`, queues `RemovePeer`, and documents queued
  add/remove ordering for the same slot. `AddPeer` is accepted for a removed current incarnation with a
  newer incarnation; `receive_hello` accepts a new incarnation for a removed slot. `RemotePeer` state
  (`acked`/`reported`/`adding`/`removing`/welcome) resets on a new incarnation; `NetPeer::receive`
  verifies `(from, incarnation)` against the current life, so old-generation packets are dropped.
- `Welcome` must encode enough per-slot life history (with incarnations) for the joiner to compute
  frames from the welcome state onward; `receive_welcome` validates the local incarnation/from.
- Bump rollback message `VERSION` and update encoding/decoding and tests that hard-code version bytes,
  message sizes, `Welcome`/`RosterEvent` literals. Update harness and `functional_test::net_summary`
  where they assume one fixed life per slot / fixed membership; `Scenario.validate` currently rejects a
  peer joining/leaving twice and must allow/reuse slots if the harness is used for reuse tests (or keep
  step 1 to direct `Session`/`NetPeer` tests and say so explicitly).
- `record_for_tests` is not part of the wire profile.

**Explicit leave and disband without the 5s freeze:**
- Today only the coordinator removes a peer, and only after `disconnect_timeout`, during which the
  whole session stalls (`max_prediction`/`history`). Add:
  - The coordinator prompt-removal API above, used by timeout and by transport `Leave`.
    Removal still uses the `max_prediction + ROSTER_LEAD_FRAMES` (~38-frame) lead, so the leaver's
    players leave ~38 frames later and players don't freeze for 5s.
  - Guest `Leave` control message with ack/resend. Guest detaches its local session/UI immediately;
    its transport stays in a short closing state resending `Leave` until acked/timeout so a lost
    packet does not cause the 5s freeze. Host queues prompt removal on first `Leave` and acks.
  - Host disband: `SessionClosed` control message with ack/resend to all guests (send repeatedly for a
    short window while host tears down); guests immediately run the leave-to-local path on receipt,
    not waiting for `session.is_removed()`. Coordinator timeout remains the fallback if a machine dies
    without a notice. Steam disconnect/member-leave events later feed the same path.
  - If the coordinator removes a peer for any reason other than that peer's own detach, send a
    control notice to the removed endpoint so it learns without waiting for timeout.
  - All online paths into local-lobby replacement (`goto_loby_seed`: console `lobby`/`new`/`restart`,
    pause-menu Lobby) must route through `leave_net_session` (sending `Leave`/`SessionClosed`); simply
    removing the online refusal from `goto_loby_seed` would silently drop the session.
- **Nonzero-start checks** (verify/test before building on it): checksum ring modulo around nonzero
  starts/interval, `Timeline::state_at/events_at/replay` when history wraps shortly after `N`,
  `prepare_welcome` with `from_frame` far beyond `N`, `receive_welcome` setting
  `local_last = start.max(my_from - 1)` and held joins/pending presses in `NetPeer`.
- Note `frame_player_inputs` loops over `peer_count` slots and `PlayerInputs::set` resizes to the
  highest player ID + 1. A capacity-4 session's `GameState.player_inputs` length (and therefore
  checksums) differs from a local or smaller-capacity session for the same inputs. Within one session
  all peers agree; reference tests must use the same capacity.

### 4. Client lifecycle: promote, join, leave, and async pending connections

Add explicit methods rather than overloading launch-time `Client::start_net` (which assumes a fresh
client: it resets `PlayerInputController`, sets `Game.net` directly, and does not rebuild
`SceneState`/UI/reactions):

- **Pending connection:** store a transport connection/pending-handshake object on `Client` (not inside
  `Session`) and tick it at the start of every `Client::tick`, before the title-screen and pause early
  returns. It runs the handshake, `JoinAccept`/Welcome detection, timeout/cancel, and control ack/resend.
  On `Welcome` completion it calls the install path below before the normal input/net tick, so the old
  local controller's inputs never reach the guest session. `net_join` returns immediately and the join
  installs when Welcome arrives; console/status reports connecting/accepted/failed.
- `Client::promote_to_net_host(...) -> Result<(), String>`
  - Build `NetPeer::new` from `game.local.top_state()` and `game.local.map().get_seed()` with capacity
    `MAX_PEERS`; build/attach `NetGame` + host transport.
  - Preserve session/scene/controller/reactions/big text; clear title/`t_leave_title_screen`/pause;
    set existing player entities to `constant_hops = true` with reset `ConstantHop`; assert peer 0
    ownership; refuse if already online.
- **Join install (on `Welcome`):**
  - Reset the client's session/UI/scene state (factor the reset work out of `goto_loby_seed`, but do
    not trigger its transition noise/whiteout/screenshake/car sound):
    - clear `title_screen`, `t_leave_title_screen`, `pause`;
    - new `PlayerInputController` with `peer = assigned PeerId` (discard old local bindings/players;
      this window's players join by pressing);
    - new camera/`prev_rules`/big text/actor controller;
    - **unconditionally new `SceneState`** built from the committed scene key even if the key equals
      the old local `SceneKey` (two different lobby games can both be `(game_id 0, round_id 0)`);
    - player entities rebuilt from committed state; camera placed from committed state.
  - **Reaction catch-up:** the Welcome state is at the coordinator's confirmed frame, and catch-up
    advances `committed` from there to the host's current frame; normal `Reactions` would fire every
    historical committed frame. Add an explicit skip/start mechanism (e.g. `Reactions::start_at(frame)`
    with a skip-until target = `Welcome.frame` that suppresses the `committed < reacted_to` rewind
    guard and clears `FiredKeys`), so no historical effects/sounds fire during catch-up; only frames
    committed after the join point react normally. Test this.
  - Use the host's `seed` directly via `u32`/`Map::exact_seed` where needed; `Client.seed` is a
    `String` and hashing a string will not reproduce the host's map. For a joining client, the local
    timeline is discarded until leave; a later leave installs a fresh random local lobby (or an
    exact-seed install API if needed). Do not inherit stale `GameConfig` from the old local timeline.
  - `BigTextController` is fresh, so joining during `EndWinner`/`RoundCooldown` does not replay the
    winner announcement/pinwheel; accepted for now (state and scene are correct), or seed from state
    later.
  - If the joining instance was online/hosting, close/replace its old session first (its peers fall
    back/are removed as above).
- `Client::leave_net_session()`
  - Detach the network session and install a fresh local lobby (reuse the reset path, no stale config/
    online refusal). Send `Leave` (guest) or `SessionClosed` (host) through the transport/control
    resend state as above.
  - Host leaving disbands: send `SessionClosed`, tear down transport, install local lobby.
  - Guest leaving: send `Leave`, detach immediately, install local lobby.
- Launch `--net` can stay as the static-roster test path initially (or be rebuilt on the same
  primitives later). Runtime host/join must not repeat launch-only side effects in `main.rs`
  (side-by-side window layout, muting peer != 0) — real online clients need their own audio.

### 5. Runtime NetGame/transport changes

`NetGame` currently assumes a static `NetArgs.peers` list (`NetGame::start` binds
`args.peers[local_peer]`, sends to `args.peers[to]`, matches receives by source address). For runtime
sessions:

- Split transport from rollback session setup: host binds/listens on a chosen address/port and keeps
  a mutable endpoint table; guest binds an ephemeral/any port and sends `JoinRequest` to the host.
  `NetGame` receives a singleton `NetPeer` already created from host state or after `JoinAccept`,
  not always built by `NetGame::start`.
- Transport seam must be real, not just a `SocketAddr` field: keep endpoints opaque/transport-defined
  and split transport-neutral handshake fields (version, peer ID, incarnation, session profile, seed)
  from UDP endpoint exchange. `Session` still sends to `PeerId`; the transport routes. Steam later
  maps Steam lobby membership/owner/Steam IDs to peer IDs (incarnation assignment still in host
  handshake) and routes/Steam networking messages, with Steam disconnect/member-leave events feeding
  the prompt-leave path. Runtime lifecycle methods must exist in publish builds; console commands
  remain dev tooling.
- Receiving UDP: look up source endpoint in the current peer table; on a host, handshake/control
  packets from unknown endpoints are handled by the lobby handshake; rollback packets from unknown
  endpoints are dropped. Sending routes rollback messages to peer endpoints; control messages use the
  ack/resend protocol (Join, PeerTable, Leave, SessionClosed, notices).
- **Static `--net`/`--net-peers` compatibility is broader than one file:** loops over
  `args.peers.len()` in `NetGame` status/log/overlay and `functional_test::net_summary` index
  `session.lives()` and report `peers_removed`/`connected`; runtime capacity 4 with some peers absent
  must distinguish capacity vs reserved/present/removed and not report never-used slots as
  "waiting for peer N". Keep the static path's behavior and JSON shape intact for existing tests
  (`test_net.py`, loopback scenes). `NetGame::start`'s `peer_count < 2` check must not apply to a
  runtime host with only peer 0 active. `Loopback::new` assumes a static founders/start state;
  runtime host/join tests need either a loopback extension or localhost UDP tests.
- Console commands for the first implementation (dev/test):
  - `net_host [port]` (or `[advertise_addr:]port`) — promote current local game to host on that UDP
    port, printing the reachable address to give to joiners.
  - `net_join <addr:port>` — start async join handshake and install on Welcome.
  - `net_leave` — leave/disband and return to a local lobby.
  - Status output (`net`, F2 overlay) reports host/guest, local peer ID/incarnation, capacity,
    present peers and connection/handshake state; `net_lag`, `net_bot`, `net_device`, `net_stop` keep
    working where applicable.
  - Drive from startup with `-c`, e.g. `-c "net_host 7000"` and `-c "net_join 127.0.0.1:7000"` in two
    plain instances.

### 6. Mid-round and join behavior

- A joiner's players join as `Waiting` until the next lineup per core rules; the joining window
  installs and renders the host's current round until then.
- Joining during a round/cooldown/winner/end screen installs that state and scene; it does not replay
  past sounds/effects. Mid-round/winner joiners don't get historical reactions; winner announcement
  is absent unless seeded from state later.
- Leaving and rejoining uses peer incarnation/reuse (above); up to `MAX_PEERS - 1` guests can be
  present at once, not over the session lifetime.

## Implementation plan (ordered)

1. **Rollback prerequisites** (`rollback`):
   - Peer incarnation/reuse support and wire version bump; per-slot life history/frame-aware lookup;
     `NetPeer`/Session receive validation; current `lives()` view + API migration.
   - Prompt coordinator removal API (`request_remove`), explicit leave/disband notices semantics;
     queued add/remove ordering; guards/duplicate handling.
   - Tests: nonzero-start/late-join with capacity > founders and same-capacity reference;
     checksum/history/ring edge cases; held joins/future `from_frame`; old-generation packets ignored;
     Welcome/replay around removal/rejoin boundary; fill/free concurrent joins and immediate
     leave/rejoin; explicit leave/disband no 5s stall. Update rollback message tests (version bytes/
     sizes) and harness assumptions; add nonzero-start mechanism to harness or direct `Session`/
     `NetPeer` tests (scenario currently starts at frame 0 and rejects double join/leave).
2. **Transport handshake/control and runtime roster** (`windows/src/net_game.rs` + new transport module):
   - Transport envelope/framing, reliable control messages (seq/ack/resend: JoinRequest/Accept/Reject,
     PeerTable, Leave, SessionClosed, notices), idempotent assignment/reservation expiry/busy, session
     profile/seed exchange, endpoint table routing, host address advertisement.
   - Refactor `NetGame` construction/status/overlay for capacity vs present peers while preserving
     static `--net` path and functional JSON.
   - Unit tests for encoding/decoding, loss/duplication/reorder/outage handshake, lost Leave/
     SessionClosed, full/reject/version mismatch, endpoint updates, unknown sources.
3. **Client lifecycle** (`client.rs`, `game.rs`, `reactions.rs`, `world.rs`):
   - Factor reset; host promote (preserve state/entities/bindings, constant hops, title/pause);
     pending join ticked through title/pause; install after Welcome (new scene unconditionally, no
     transition effects, reaction skip/start-at, controller reset, exact seed handling); leave/
     disband through control path; static `--net` sanity; publish-build methods without dev console.
   - Tests: promote from title/lobby/mid-round/warmup/cooldown/winner/all-left/paused with players
     and bots; join into all phases from title/lobby/another game/another session, same/different
     SceneKey, verify scene/entities/camera/no historical reaction burst/bindings/seed; title/pause
     async join; leave and disband both sides with no 5s stall; existing local scene captures identical.
4. **Console commands/scripts/integration** (`console.rs`, scripts, functional tests):
   - `net_host`, `net_join`, `net_leave`, help/autocomplete; localhost two-instance test (existing
     `RT_NET=1` style or in-process loopback); handshake loss/outage tests; rejoin; mid-game join;
     leave/disband; rerun full functional suite and static `test_net.py` loopback/UDP tests.
5. **Steam later**: transport/lobby implementation on the same interface, Steam IDs/ownership/
   disconnect events feeding peer assignment/reuse and prompt leave; no UDP address exchange.

## Decisions taken

- Peer-ID reuse is required; use incarnation/generation with per-slot life history (section 3), not a
  finite lifetime guest-slot limit.
- Host promotes the underlying game state and clears title/`t_leave_title_screen`/pause;
  joiner installs only after `Welcome` with a fresh scene/reaction skip.
- Prompt leave/disband uses reliable control notices + coordinator removal API; 5s timeout is only
  the crash fallback. Removal still takes the ~38-frame roster lead.
- Static `--net`/`--net-peers` stays as the static test path initially; runtime host/join uses the new
  transport/handshake and shares NetGame session code.
- Joining during winner/cooldown accepts no historical winner announcement/pinwheel initially.
- Session profile (full protocol `SessionConfig` fields or versioned fixed profile) is exchanged in
  the handshake; `record_for_tests` is not negotiated.
