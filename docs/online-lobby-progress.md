# Online lobby: progress and gaps

Status: hosting, joining and leaving work over UDP from the console; merged with `client-lifetimes` (`Client::install_session`
installs and replaces every game, telling a networked one's other machines). This follows on from the design in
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
- `Client::begin_join_net` + `PendingJoin` ticked first in `Client::tick`, before the pause and title-screen early
  returns. Once welcomed, `install_joined_net` installs it like any new game (`install_session`): this peer's
  controller, reactions from the committed frame on (nothing from before it joined), a fresh scene.
- Leaving (`Client::leave_net_session`, or anything else that starts a local game) sends Leave (guest) or SessionClosed
  (host) unless the host already closed it, from `install_session`; `PendingClose` resends it until it's answered.
  The local lobby has the default config and a random seed.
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

## The lifecycle, and what tests it

Checked on good, laggy and lossy links (up to 200ms and 30% loss) unless it says otherwise. The unit tests
(`windows/src/net_game/tests.rs`) run up to five machines over real UDP in one process.

| What | Tested by |
|---|---|
| The host gives each machine a slot (peer id) and an incarnation; a slot's reused, with the next incarnation, once its machine's gone | `machines_come_and_go_on_any_link` |
| Several asking at once get a slot each; one asking twice (a request sent again) gets one | `machines_joining_at_once_get_their_own_slots` |
| A full game says so, and lets the next in once someone's gone | `a_full_game_turns_machines_away_until_someone_goes` |
| Giving up on a join at any point leaves nobody waiting | `a_join_given_up_on_leaves_nothing_behind` |
| A machine leaving is let go at once; one that vanishes, after the timeout (5s) | the first, `a_machine_that_vanishes_is_removed_and_its_slot_reused` |
| The host leaving ends it for everyone at once | `the_host_going_ends_it_for_everyone_on_any_link` |
| Only the host can end it or say who's where | `strangers_and_guests_cannot_end_the_game` |
| Hosting from any point of a game changes nothing about it until someone joins | `test_lifecycle.py`, `test_hosting_*` |
| Leaving for a local lobby, then playing a local round | `test_lifecycle.py`, `test_leaving_a_networked_game_for_a_local_one` |
| Two real windows: joining, and closing either one | `test_net.py`, `NetWindows` (`RT_NET=1`) |

Going back to a local game is always to a new lobby: the host leaving doesn't keep its game going on its own.

## Gaps and remaining work

- **Console-only.** No menu, Steam overlay or publish-build way to host, join or leave.
- **Steam.** The wire is where it goes: a `Link` for Steam's messages. Addresses are `SocketAddr` throughout
  (`endpoints`, `PeerTable`), which a Steam id would have to replace or map to. A Steam lobby's owner and members become
  peers, and a member leaving feeds `handle_leave`.
- **Speed with three or more machines.** Guests talk to each other directly, so two guests who are each 60ms from the
  host can be 120ms apart, and past about 130ms (8 frames, `max_prediction`) the game slows for everyone: about 80%
  speed with three machines 60ms from the host, under half at 100ms with jitter. A longer prediction window, or input
  delay, trades that for bigger corrections (`docs/next-steps.md`, decisions 4 and 5).
- **LAN, with two guests on different PCs and one on the host's**: guests are told each other's address as the host sees
  it, and the host sees a guest on its own PC at a local one. Steam won't have this.
- **Not tested**: a joiner's window drawing the round it arrives in the middle of (scene, camera, no sounds from before
  it), or a join landing while the menu or the title screen's up. The rollback harness doesn't do slot reuse or a start
  part way through (the tests above do).
- `-c "net_join ..." "net_bot on"`: the second runs before the join's landed, so it does nothing.
- `Client::start_net` (`--net`) is still its own way in, for the tests and scripts.
- Joining during the winner screen shows no winner announcement.
