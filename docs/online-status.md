# Online play: where we are

Handover note, 9 December 2026, brought up to date 14 December: the state of the online (rollback) work, what's
left open, and where to pick up.
Details live in `docs/rollback.md` (how it works), `docs/reactions.md` (effects under rollback) and
`docs/next-steps.md`, "Online play (rollback): decisions needed".

## Git

- `main`: everything below. `reactions` merged in on 13 December (with `main`'s loopback networked games, glitch
  pass, colour grade and fish), pushed. The `reactions` branch is done with: new work goes on `main` or a new
  branch.
- What `reactions` brought, in order: the reactions MVP (`9fb4875`), this note, your shadow and dust tuning
  (`8dc710b`), constant length hops (`75edadc`), online play decided as rollback over Steam peer to peer
  (`8c333d6`), the reactions cleanup (`6c812f5`), `Client::view()` / `Client::committed()` and "complete" renamed
  "committed" (`058a08d`), core events (`2200a41`), constant length hops at a steady speed with every move drawn
  as a hop (`4108732`), and other windows' toads turning to face their hops (`d3d6cf2`).
- Since, on `main` (pushed): the audit's fixes (`fe098e6`: the winner-screen crash, unbounded growth) and cleanup
  (`e808de7`), and the players plan's steps 1 to 3: ids are owners (`24f36f8`), joins and leaves through core
  (`8a97b3f`), networked games joining from the lobby (`50c7db0`).

## What exists

| Piece | Where | State |
|---|---|---|
| Simulation in ticks, `Sim`, joins and leaves as inputs | `core` | Done. Ids are owners (`peer * 8 + slot`, 8 players at most); core picks each joiner's skin and spawn spot. |
| Rollback: `Timeline`, `Session`, messages, lifecycle | `rollback/` | Done. Peer 0 coordinates; machines join (hello/welcome, catch-up) and are removed after a timeout; confirmed frames never change. |
| Harness | `rollback_harness/` | Done. Fake network (delay, jitter, loss, duplication, outages, cut links, drift, freezes, joins, leaves), bots and random players, every confirmed frame checked against a reference run. The lobby too (boarding the raft, drowning and rejoining, more players than fit, the winner screen), joins and leaves timed by the game's phase. 35 scenario tests; soaks of hundreds of runs pass (over a thousand of lobby ones); planted bugs are caught. |
| Two windows on one PC | `windows/src/net_game.rs`, `scripts\net_local.bat` | Works over localhost UDP. From the lobby, players join by pressing (up to 8 a window, 8 in all), skins game state. |
| Hosting, joining and leaving a running game | `net_game.rs`, `net_control.rs`, `net_wire.rs` | Works over UDP from the console, on laggy and lossy links. No menu until Steam. `docs/online-lobby-progress.md`. |
| Dev tools | console `net`, `net_lag`, `net_outage`, `net_bot`; F2 status line, F3 lag presets; `cargo g` | Done. |
| Presentation | `Client::view`, `Client::committed`, `hop_drawing.rs` | Movement predicted; outcomes (alive, round ends, winners) from the committed frame; late remote hops drawn at constant length. |
| Events | `core/src/events.rs`, `windows/src/reactions.rs` | Core emits what happened each tick; effects fire from them, each kind committed or speculative. |
| Measurements | `scripts/rollback_sweep.py`, table in `docs/rollback.md` | What a player would see corrected, by one-way delay. |

To play: `cargo g` (builds), then `scripts\net_local.bat` (you on arrows, a bot in window 1; `pad` for two
people). In the game, backtick opens the console; `net_lag 50` sets 50ms each way.

## What testing has shown

- 50ms one way "looks roughly good" (playing against a bot). The winner announcement flashing up wrongly was
  found and fixed: outcomes now wait for the committed frame (about one one-way trip, 3 frames at 50ms).
- Remote hops are always seen late: two thirds through at 60ms, a whole hop at 100ms. Past about 100ms one way
  the 8 frame prediction window stalls the game.
- A dropped peer freezes everyone until the coordinator's timeout (5s), then it's removed and the game goes on
  (`test_net.py`, `net_stop`). Peer 0 starts the session and every other window joins it (hello, welcome), as
  machines will join a Steam lobby; windows start in any order.

## Reactions (branch `reactions`)

The answer to "when do effects commit": core's simulation emits events (what happened each tick: hops, pushes,
deaths with their cause, round and game transitions), and effects are reactions to them, fed by one driver
(`windows/src/reactions.rs`): a committed pass over each committed frame's events (once, in order), and a
speculative pass over predicted frames for events whose `policy` is speculative (a window's own hops and pushes),
fired once by key. Moved so far: hops and pushes (sound, dust, rumble), deaths (corpse, sound, shake), the round's
end (winner announcement), the round's start (corpses cleared). Across a round changeover everything is drawn from
the committed frame. Checked: every scene's states and captures identical to before events, two windows behave,
and the harness checks every peer's committed events are exactly the reference run's. Details: `docs/reactions.md`.

Concerns from the review, in the order I'd tackle them:

1. ~~Small fixes~~ (done): clearing `created_corpse` at a round's start is a reaction (now to `RoundCountdown` and
   `BackToLobby`),
   the driver borrows the client's fields directly (no `std::mem::replace`) and finds players with a loop (no
   closures), and reactions are an enum run from two lists (`COMMITTED_REACTIONS`, `SPECULATIVE_REACTIONS`).
   Captures of deaths and round changeovers identical before and after.
2. ~~The drawn state is a composite~~ (done): `NetGame::show` wrote predicted positions with committed's rules
   state into the client's timeline, read through `timeline.top_state()` everywhere. Now every read for drawing
   and effects says which it wants: `client.view()` (positions, hops, cars and logs, rows) or
   `client.committed()` (the rules state), and `client.map()`; input and bots think on the
   predicted present (`Game::predicted`), not the composite. The same mix as before, made explicit,
   so it shows what to question next: the camera follows committed's `screen_y` while players are drawn
   predicted (so near the bottom edge a predicted player can be below a screen that hasn't scrolled yet); the
   lobby raft is placed from committed (the lobby isn't online yet); `to_public` places a player with the view's
   position but committed's rules. Local game captures identical (366 frames over 14 scenes); a two-window game
   at 80ms with jitter and loss through three rounds, a game won and the next game started, no desyncs or panics.
   Terminology: "complete" (the last frame with every input) is now "committed" everywhere, and the reactions'
   "certain pass" the "committed pass" (`Session::committed_frame`).
3. ~~Some effects still diff ticks~~ (done: step 5 of `docs/players-plan.md`): every effect is a reaction to a
   core event now; only props and the camera compare (committed) states, to rebuild the scene.
4. ~~Where events come from~~ (done): core emits them (`core/src/events.rs`), knowing nothing about networking:
   write-only, not in `GameState`, kept per frame by `Timeline`. The client's reactions (with a `policy` per kind:
   committed or speculative), the harness and the functional tests' JSON all read them: one definition. See
   `docs/reactions.md`. Every scene's states and captures identical; the JSON changed only where comparing states
   had been wrong (a pushed player's extra `hop`, the game's last `round_won`, lobby drownings now a `death`, new
   `slide`s).
5. ~~Chained hops get no sound or dust~~ (done): a hop on the landing tick is a `Hop` event like any other.

## Remote hops: constant length (`windows/src/hop_drawing.rs`)

Another window's hop is first seen late, partway through: its input arrives a one-way trip after it happened, and
the rollback puts the player `t0` of the way through the hop (two thirds at 60ms, all of it at 100ms). The scheme
(details in `docs/rollback.md`, "Presentation under rollback"):

- A hop has two halves that behave differently. Until halfway the player can still be pushed off it
  (`MovingState::past_halfway`); past halfway they count as on the target (pushes push them from there, a player
  hopping in behind isn't blocked). So the first half must stay in step with the simulation, and the second half
  can be drawn late without misdrawing anything a push depends on.
- A hop of length `L` first seen at `t0` is drawn for `L` ticks from when it's seen, at a steady speed:
  - `t0 < 1/2`: from `t0` to the end. Before halfway that trails the simulation by at most 1/16 of a tile (it was
    first built with the first half in step and the second half slowed; the steady speed drops the visible
    slowdown at halfway).
  - `t0 >= 1/2`: from halfway to the end.
  - A hop seen at its start (every one of this window's own) is drawn exactly as simulated.
- Every move is drawn as a hop. A move the simulation made entirely between two frames seen (a hop seen 8 or more
  frames late, a push 6: both common at 60-100ms, and it happens to this window's own toad when someone pushes it)
  used to be drawn as a jump of a whole tile; it's now drawn as a hop seen once it was over, and moves made while
  a hop's still being drawn queue behind it. Only a move further than a hop and a half (a new round's start line)
  jumps. Checked by `no_move_is_drawn_without_a_hop` (and `_with_jitter`) in `windows/src/hop_drawing/tests.rs`,
  and in two bot windows at 80ms with jitter and loss: dozens of drawn jumps during rounds before, none after.
- Costs: a jump of up to half a tile when a late hop is first seen; the drawn landing trails the simulation's by up
  to half a hop. A next hop from where the drawn one lands waits for it to land; a rollback that changes the hop
  draws the new one from where the player is drawn; one that undoes it is drawn going back. Drawn hops move on
  with the simulation's frames, so they wait while a session stalls.
- Measured (two bot windows, release): remote hops drawn over 8 frames at 30, 60 and 100ms (a local hop is 8 with
  its landing frame), against 1-4 frames for `smooth` at 60ms and 1-2 for `raw` at 100ms.
- Open: `@Incomplete` on and off logs the drawn start drifts with the target. Not yet judged by eye at 60-100ms
  (decision 3 in `docs/next-steps.md`). Hops are drawn from the view's state, so `Pushed` events' effects and the
  drawn hop can disagree by a few frames for remote players (the effects wait for the committed frame).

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

1. ~~Clean up `reactions` and merge it~~ (done, merged into `main` 13 December). The remaining transitions (3)
   are step 5 of the players plan.
2. **Players through core** (`docs/players-plan.md`, the working plan): steps 1 to 3 done (ids are owners, joins
   and leaves as inputs with skins as game state and bots as slots, networked joining from the lobby, up to 8 a
   window and 8 in all), step 4 (outfit switchers as game state) and step 5 (every effect a reaction to an event).
   The players plan is done; next is the Steam transport.
3. **Steam peer to peer transport.** Real games between machines, wired through Steam's networking:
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
4. **The online lobby on a Steam lobby**: machines join through `Hello` (the players plan has already made their
   players join by pressing, skins game state, and drowning a removal online too).
5. Then the remaining decisions above: input delay, the prediction window, pausing, host migration.
