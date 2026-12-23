# Online lobby: progress and gaps

Status: work in progress on the `online-lobby` branch. This follows on from the design in
`docs/online-lobby.md` (plan, reviewed independently before implementation started).

## Commits on this branch

- `84ee1bd` — design plan (`docs/online-lobby.md`)
- `9269b30` — rollback prerequisites: peer incarnations/slot reuse, prompt coordinator removal,
  nonzero-start late-join tests
- `00864ee` — runtime network sessions: UDP control handshake, dynamic peer roster, host
  promotion/join/leave lifecycle, console commands

## Implemented so far

### Rollback

- **Peer incarnations and slot reuse:** `PeerLife` carries an incarnation; `PeerLife` history is kept
  per slot (`lives` current plus `past_lives`) with frame-aware `life_at` lookup. `frame_player_inputs`
  uses the active incarnation and emits players leaving from old incarnations.
- **Wire format:** rollback `Message::VERSION` is now 4; `Hello`, `Inputs`, `Welcome`, `AddPeer` and
  `RemovePeer` carry incarnation data. `Welcome` carries per-slot life history and from/to
  incarnations.
- **Old-generation rejection:** `Inputs` from a previous incarnation are dropped; `receive_hello` and
  `AddPeer` accept a new incarnation only after the slot is removed and only with a higher
  incarnation.
- **Prompt removal API:** `Session::request_remove` / `NetPeer::request_remove` queues a removal
  without waiting for the disconnect timeout (still subject to the normal roster lead frames).
- **Pruning:** past lives are pruned once they leave the timeline history.
- **Session metadata helpers:** `Session::next_incarnation`, `Session::welcome_frame`.
- Tests added: nonzero-start late joiner agreement, removed peer rejoining the same slot with a new
  incarnation, prompt coordinator removal; all existing rollback message tests updated.
- **Not done yet:** the rollback harness scenario model still assumes one join/leave per peer and
  starts scenarios at frame 0; reuse/nonzero-start are tested directly in `Session` tests rather than
  through the harness.

### Control protocol and runtime transport

- New `windows/src/net_control.rs`:
  - Tagged control framing separate from rollback `Message` (cannot collide; currently tag `0xe0`,
    control version 1).
  - `JoinRequest` / `JoinAccept` / `JoinReject`, `PeerTable`, `Leave`, `SessionClosed`, `Ack`.
  - Sequence/ack/resend state (`ControlState`); pending messages resent and dropped after a timeout.
  - `SessionProfile` carrying peer count, prediction/input-delay/checksum/history/time-sync/timeout
    fields; `record_for_tests` is not sent.
- `NetGame` runtime support:
  - Dynamic `peer_count` and endpoint table separate from static `NetArgs.peers`.
  - Host assignment is idempotent per endpoint+nonce, with reservation expiry, free-slot search
    (only slots whose current incarnation is removed are reusable), incarnation assignment and
    `JoinReject` when full.
  - `JoinAccept` includes assigned peer ID/incarnation, seed, profile and current peer endpoint list.
  - `PeerTable` updates on additions/removals; peers route rollback packets by endpoint table.
  - `Leave` triggers `Session::request_remove` and endpoint removal; `SessionClosed` marks the guest
    closed; `PendingClose` keeps the socket/control channel around briefly to resend leave/disband
    notices until acked/timeout.
  - `PendingJoin`: async JoinRequest retry -> JoinAccept -> `NetPeer::join` -> wait for Welcome/catch-up
    setup, returning a `NetGame` when joined.
- Static `--net` / `--net-peers` / `--net-loopback` paths still compile and pass their existing tests;
  `functional_test::net_summary` now uses `NetGame::peer_count()`.

### Client lifecycle and commands

- `Client::promote_to_net_host`: promotes the current local `GameState` and `Map::get_seed()` to a
  runtime host in place. Keeps existing scene/UI/controller/reactions; clears title/pause;
  sets existing `PlayerLocal` entities to `constant_hops = true` and resets `ConstantHop`; asserts
  peer 0 ownership only indirectly (local players are peer 0 slots).
- `Client::begin_join_net` + `PendingJoin` ticked at the top of `Client::tick`, before the pause and
  title-screen early returns. On Welcome completion, `install_joined_net`:
  - resets session/UI containers and creates a fresh `SceneState` unconditionally;
  - sets the controller peer ID to the assigned peer;
  - starts reactions with `Reactions::start_at(welcome_frame)` to skip catch-up history;
  - clears title/pause and creates entities from committed state.
- `Client::leave_net_session`: sends Leave (guest) or SessionClosed (host) unless already closed, hands
  the socket/control to `PendingClose`, installs a fresh local lobby with default config and a random
  seed. `goto_loby_seed` routes online calls through this leave path; `leave_lost_session` also
  handles closed sessions.
- Console commands: `net_host [port] [advertise_addr]`, `net_join <addr:port>`, `net_leave`.
  `net_join` is async; `-c "net_join ..."` starts it before the first tick.
- Existing `--net` startup still uses the old `Client::start_net` path (not rebuilt on the new
  runtime primitives yet).

### Verification

- `cargo test --manifest-path rollback/Cargo.toml`: 26 passed.
- `cargo test --manifest-path rollback_harness/Cargo.toml`: 39 passed.
- `cargo test --manifest-path windows/Cargo.toml --no-default-features`: 90 passed (includes new
  `net_control` encoding/ack tests and a runtime host/join/player-join/leave UDP test).
- Full functional suite: 28 passed, 2 skipped (real UDP tests).
- Manual two-process localhost UDP check (`--screenshot ... -c "net_host 7101"` and
  `-c "net_join 127.0.0.1:7101"`): guest joined with the host's seed, both reached confirmed frames
  with no stalls.
- Existing `test_net.py` updated for `-c lobby` now leaving the session; `test_net` loopback suite
  passes (10 tests, 2 real-UDP skipped).

## Gaps and remaining work

### Missing automated coverage

- No end-to-end loss/duplication/outage tests for the runtime control handshake. `ControlState` has
  unit tests for round-trip/bad bytes/ack, and `NetGame` has one localhost happy-path test, but
  `JoinAccept` loss/reorder, `PeerTable` loss, duplicate `JoinRequest`, full/reject/version
  mismatch, and reservation expiry are not tested.
- No test for **host disband** (`SessionClosed` / `PendingClose` delivery) or a coordinator removing a
  peer for a reason other than that peer's own Leave.
- No test for joining/fast-rejoining while a removal is still in its roster lead, concurrent joiners,
  or filling all `MAX_PEERS` slots and rejecting the next machine.
- No test for reaction catch-up suppression (`Reactions::start_at`) during a real join; no test that a
  join into two different games with the same `SceneKey` replaces `SceneState` unconditionally.
- No test for host promotion from title / mid-round / warmup / cooldown / winner / paused, or for
  host `constant_hops` drawing after promotion.
- No automated real-window runtime host/join test (`RT_NET` style) for `net_host` / `net_join`;
  only the unit UDP test and the manual check above. The runtime commands are not yet used by
  scripts or functional scenes.
- No harness coverage for peer reuse/nonzero-start (direct `Session` tests only); the harness
  `Scenario` still disallows a peer joining/leaving more than once and starts at frame 0.
- No direct test that old-incarnation packets through `NetPeer` are dropped after a slot is reused
  (covered at the `Session` level by the rejoin test only indirectly).

### Behaviour / design gaps

- **Control messages bypass fake network conditions.** `ControlState` sends and receives directly on
  the UDP socket, not through `NetGame`'s fake delay/jitter/loss/outage path; `net_lag`/`net_loss`/
  `net_outage` currently affect rollback frames only, not JoinRequest/JoinAccept/PeerTable/Leave/
  SessionClosed. Handshake tests under fake loss/outage need either this hookup or a test transport.
- **Transport is still concrete UDP.** `NetGame` and `net_control` carry `SocketAddr` directly and the
  runtime path is UDP localhost/LAN only. The planned transport seam (opaque endpoint/route,
  Steam lobby/Steam IDs, reliable control over Steam networking, disconnect events feeding prompt
  leave) is not built. `net_host` advertises `127.0.0.1:<port>` by default; LAN needs an explicit
  `advertise_addr`; there is no address discovery or NAT handling.
- **Fast rejoin during removal lead:** a slot is reusable only once its current life is marked
  removed; an immediate rejoin while the removal event is still queued either takes another free
  slot or gets `JoinReject full`, not a queued add behind the removal. The plan allowed this as a
  first-cut rule, but the UX should be reviewed.
- **No removal notice for a peer removed by the coordinator for other reasons.** `Leave` is handled,
  `SessionClosed` reaches dispatching guests, but the plan's "notice to a removed endpoint" case is
  not implemented (currently only relevant to future kick/removal features).
- **Console-only UI.** `net_host`/`net_join`/`net_leave` are dev console commands; there is no menu,
  Steam overlay/lobby UI, or publish-build user path yet. Runtime lifecycle methods exist on
  `Client`, but nothing triggers them from UI.
- **Join command sequencing:** `-c "net_join ..." -c "net_bot on"` does not work yet because the
  second command runs before the async join has installed `Game.net`; there is no command queue for
  "after joined".
- **`Client::start_net` duplicate path:** static `--net` startup still exists separately from runtime
  host/join; it has not been rebuilt on the new primitives (intentional short-term compatibility,
  but two paths to maintain).
- **Online `goto_loby_seed` now leaves the session** rather than refusing; the old functional test
  was updated to expect `net == null` and a local lobby. Pause-menu Lobby routes through
  `goto_loby_seed` (leaves), which should be checked in UI behavior.
- **`do_game_config` still reads `game.local.top_state()`** instead of committed state while online
  (known from `docs/client-followups.md`); stale local config is visible there.
- **`Reactions::skip`** does not clear `skip_until`; likely harmless but worth cleaning when adding
  reaction catch-up tests.
- **`BigTextController` is fresh on join**: joining during winner/cooldown skips the historical
  winner announcement/pinwheel (accepted as a first cut in the plan).
- **Docs are stale:** `AGENTS.md`, `docs/rollback.md`, `docs/online-status.md` still describe the
  old `--net`/`--net-peers` flow and don't mention runtime host/join/leave or the message version
  bump; `docs/online-lobby.md` still says "not implemented yet".
- **`rollback_harness` scenario model** needs updating if reuse and nonzero starts are to be soaked
  through the harness rather than only direct unit tests.
- `net_stop` only works for loopback; runtime UDP sessions have no equivalent test hook for killing a
  remote peer.
- Branch has not been merged back to `main` yet.

## Suggested next steps

1. Extend tests: host disband/SessionClosed, handshake loss/duplicate/full/reject/version mismatch,
   reaction skip during catch-up, host-promotion phases/constant_hops, and an automated two-process
   runtime host/join test.
2. Route runtime control traffic through the fake network conditions (or add a deterministic control
   transport for tests), then test reliable leave/disband under loss.
3. Add harness support for nonzero start frames and repeated join/leave on reused slots.
4. Update process docs (`AGENTS.md`, `docs/rollback.md`, `docs/online-status.md`,
   `docs/online-lobby.md`) and the progress doc as features settle.
5. Begin the Steam transport/lobby seam: abstract endpoint/routing and control delivery, map Steam
   lobby owner/members to peer IDs/incarnations, feed Steam disconnect/member-leave events into the
   prompt-leave path, and expose the runtime lifecycle through the Steam UI.
