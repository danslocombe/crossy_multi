# Online lobby: how it works and what's left

A running game can host, join and leave a networked one, over UDP, from the console (`net_host [port]`,
`net_join <addr:port>`, `net_leave`). `docs/online-lobby.md` is the plan it was built from; where they differ, this is
right.

## How it works

- **Hosting** (`Client::promote_to_net_host`): the local game becomes the session's start state, where it is, with this
  window as peer 0. The scene, players and controls stay.
- **Joining** (`Client::begin_join_net`, `net_game::PendingJoin`): the window asks the host (`JoinRequest`), which gives it
  a slot and tells it the map seed, the session's settings and where the other guests are (`JoinAccept`), or turns it away
  (`JoinReject`: full, or another version). It then says hello to the session as `--net` windows do, and once welcomed
  the game's installed like any other (`Client::install_session`), reacting from there on. Until then the window's own
  game goes on.
- **Slots** (`NetGame::joins`): peers 1 to 3. A slot's free once its machine's out of the session; whoever has it next is
  its next incarnation, which the session's messages carry (`PeerLife`), so the last one's are never taken for its.
- **Who's where**: the host sends the guests' addresses to every guest whenever they change (`PeerTable`). Guests use the
  address they joined the host at.
- **Leaving** (`Client::leave_net_session`, any other new local game, or closing the window): a guest tells the host
  (`Leave`), which has the session remove it at once; the host tells everyone (`SessionClosed`), and they go back to a
  local lobby. `PendingClose` says it again until it's answered.
- **On the wire**: control messages (`net_control.rs`) are tagged apart from the session's own, acknowledged, and sent
  again until they are. Everything goes over one `Wire` (`net_wire.rs`), so through the fake lag.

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
