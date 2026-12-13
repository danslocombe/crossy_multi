# Online play: where we are

Handover note, 9 December 2026: the state of the online (rollback) work, what's left open, and where to pick up.
Details live in `docs/rollback.md` (how it works), `docs/reactions.md` (effects under rollback) and
`docs/next-steps.md`, "Online play (rollback): decisions needed".

## Git

- `main`: everything below up to "outcomes once certain" (`f07b93b`), pushed.
- `reactions` (branch off `main`, pushed): `9fb4875`, the reactions MVP, this note, and constant length hops
  (`56d8091`). Not merged: see "Reactions" below.

## What exists

| Piece | Where | State |
|---|---|---|
| Simulation in ticks, `Sim`, joins and leaves as inputs | `core` | Done. Local game unchanged (scene JSON identical). |
| Rollback: `Timeline`, `Session`, messages, lifecycle | `rollback/` | Done. Peer 0 coordinates; machines join (hello/welcome, catch-up) and are removed after a timeout; confirmed frames never change. |
| Harness | `rollback_harness/` | Done. Fake network (delay, jitter, loss, duplication, outages, cut links, drift, freezes, joins, leaves), bots and random players, every confirmed frame checked against a reference run. 21 scenario tests; soaks of hundreds of runs pass; planted bugs are caught. |
| Two windows on one PC | `windows/src/net_game.rs`, `scripts\net_local.bat` | Works over localhost UDP. Fixed roster (one player a window), straight into a round, skins by player number. |
| Dev tools | console `net`, `net_lag`, `net_outage`, `net_bot`, `net_outcomes`, `net_hops`; F2 status line, F3 lag presets; `cargo g` | Done. |
| Presentation | `Client::view`, `Client::committed`, `hop_drawing.rs` | Movement predicted; outcomes (alive, round ends, winners) from the committed frame; late remote hops smoothed. |
| Measurements | `scripts/rollback_sweep.py`, table in `docs/rollback.md` | What a player would see corrected, by one-way delay. |

To play: `cargo g` (builds), then `scripts\net_local.bat` (you on arrows, a bot in window 1; `pad` for two
people). In the game, backtick opens the console; `net_lag 50` sets 50ms each way.

## What testing has shown

- 50ms one way "looks roughly good" (playing against a bot). The winner announcement flashing up wrongly was
  found and fixed: outcomes now wait for the committed frame (about one one-way trip, 3 frames at 50ms).
- Remote hops are always seen late: two thirds through at 60ms, a whole hop at 100ms. Past about 100ms one way
  the 8 frame prediction window stalls the game.
- A dropped peer freezes everyone until the coordinator's timeout (30s in `--net` windows, 3s by default).

## Reactions (branch `reactions`)

The answer to "when do effects commit": effects are reactions fed consecutive simulation frames by one driver
(`windows/src/reactions.rs`): a committed pass over committed frames (each once, in order), and a speculative pass
(predicted frames, fired once by key) for a window's own hops. Moved so far: hops (sound, dust), deaths (corpse,
sound, shake), the round's end (winner announcement). Across a round changeover everything is drawn from the
committed frame. Checked: local game state identical (captures differ only in hop dust), two windows behave, and
the harness checks every peer's committed pass sees exactly the reference run's events.

Concerns from the review, in the order I'd tackle them:

1. ~~Small fixes~~ (done): clearing `created_corpse` at a round's start is a reaction (`react_to_round_start`),
   the driver borrows the client's fields directly (no `std::mem::replace`) and finds players with a loop (no
   closures), and reactions are an enum run from two lists (`COMMITTED_REACTIONS`, `SPECULATIVE_REACTIONS`).
   Captures of deaths and round changeovers identical before and after.
2. ~~The drawn state is a composite~~ (done): `NetGame::show` wrote predicted positions with committed's rules
   state into the client's timeline, read through `timeline.top_state()` everywhere. Now every read for drawing
   and effects says which it wants: `client.view()` (positions, hops, cars and logs, rows) or
   `client.committed()` (the rules state), and `client.map()`; the client's timeline only mirrors the predicted
   present for input and bots (which now think on it, not the composite). The same mix as before, made explicit,
   so it shows what to question next: the camera follows committed's `screen_y` while players are drawn
   predicted (so near the bottom edge a predicted player can be below a screen that hasn't scrolled yet); the
   lobby raft is placed from committed (the lobby isn't online yet); `to_public` places a player with the view's
   position but committed's rules. Local game captures identical (366 frames over 14 scenes); a two-window game
   at 80ms with jitter and loss through three rounds, a game won and the next game started, no desyncs or panics.
   Terminology: "complete" (the last frame with every input) is now "committed" everywhere, and the reactions'
   "certain pass" the "committed pass" (`Session::committed_frame`, `net_outcomes committed|predicted`).
3. Half the effects still diff ticks: lobby and round transitions (`StateTransition`), countdown numbers and "go",
   crowns, outfit switching (also client-only state). Move them to reactions on core's events (`RoundCountdown`,
   `RoundStarted`, `RoundWon`, `BackToLobby` are already emitted for it).
4. ~~Where events come from~~ (done): core emits them (`core/src/events.rs`), knowing nothing about networking:
   write-only, not in `GameState`, kept per frame by `Timeline`. The client's reactions (with a `policy` per kind:
   committed or speculative), the harness and the functional tests' JSON all read them: one definition. See
   `docs/reactions.md`. Every scene's states and captures identical; the JSON changed only where comparing states
   had been wrong (a pushed player's extra `hop`, the game's last `round_won`, lobby drownings now a `death`, new
   `slide`s).
5. ~~Chained hops get no sound or dust~~ (done): a hop on the landing tick is a `Hop` event like any other.

## Decided

- **Online play is full rollback**, not Remote Play only.
- **Transport: Steam peer to peer.** Steam's networking punches through NAT between the players' machines and
  falls back to its relays when it can't; invites and the roster come from a Steam lobby. No server of our own.
- **Events come from core**, as an output of the simulation that core never reads back; core knows nothing about
  rollback. The client decides per kind of event when its effects show (`policy` in `windows/src/reactions.rs`).

## Decisions waiting on you

From `docs/next-steps.md` ("Online play (rollback): decisions needed") and since:

- The "when to commit to UI" rule: movement predicted, outcomes once committed. Agreed in discussion; your own death
  waits too (a push can save you).
- Late speculative effects: a system for delaying or skipping them, to design carefully.
- Round changeover: a transition, and no scene change until it's committed (the rule's in; the transition isn't).
- Later: skins as game state, the online lobby (drowning removes a toad for good today), input delay, the
  prediction window, disconnect timeout and host migration (Steam lobbies hand ownership on), pausing, the lobby
  river `@FIXME`.

## Next steps

1. **Clean up `reactions` and merge it.** The small fixes (1), `view()`/`committed()` (2), core events (4) and
   chained hops (5) are done; then the remaining transitions (3), with the events decision (4). Merge into `main` once the local game's captures are explained
   and the soaks pass.
2. **Steam peer to peer transport.** Real games between machines, wired through Steam's networking:
   - Messages over `ISteamNetworkingMessages` (in the `steamworks` crate we already use, behind the `steam`
     feature): unreliable sends suit the session (it resends what matters itself), and Steam does the NAT
     punching and relay fallback. Check what the `steamworks` 0.11 crate exposes; the raw bindings are there if
     not.
   - A Steam lobby is the session: the lobby owner is peer 0 (the coordinator), lobby members map to peer ids
     (slots), invites and joining through the Steam overlay.
   - `NetGame` (`windows/src/net_game.rs`) sends and receives through a `UdpSocket` today: pick the transport
     with an enum (localhost UDP or Steam), keeping UDP and the fake lag for testing on one PC and in the no-Steam
     dev build.
   - Testing needs two machines on two Steam accounts (one account can't message itself). Write down how to run
     it, and keep the harness and `net_local.bat` as the everyday checks.
   - Disconnects: Steam reports a dropped connection or a member leaving the lobby; feed that to the session
     rather than waiting for the timeout.
3. **The online lobby, on the Steam lobby.** Machines join through `Hello` instead of a fixed roster (the session
   supports it), skins in the game state, what drowning does online, more than one player per machine.
4. Then the remaining decisions above: input delay, the prediction window, pausing, host migration.
