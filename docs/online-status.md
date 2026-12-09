# Online play: where we are

Handover note, 9 December 2026: the state of the online (rollback) work, what's left open, and where to pick up.
Details live in `docs/rollback.md` (how it works), `docs/reactions.md` (effects under rollback) and
`docs/next-steps.md`, "Online play (rollback): decisions needed".

## Git

- `main`: everything below up to "outcomes once certain". Two commits not pushed: `3a3aad5` (`cargo g`) and
  `f07b93b` (outcomes once certain). Pushed up to `4780243`.
- `reactions` (branch off `main`, not pushed): `9fb4875`, the reactions MVP, and this note. Not merged: see
  "Reactions" below.

## What exists

| Piece | Where | State |
|---|---|---|
| Simulation in ticks, `Sim`, joins and leaves as inputs | `core` | Done. Local game unchanged (scene JSON identical). |
| Rollback: `Timeline`, `Session`, messages, lifecycle | `rollback/` | Done. Peer 0 coordinates; machines join (hello/welcome, catch-up) and are removed after a timeout; confirmed frames never change. |
| Harness | `rollback_harness/` | Done. Fake network (delay, jitter, loss, duplication, outages, cut links, drift, freezes, joins, leaves), bots and random players, every confirmed frame checked against a reference run. 21 scenario tests; soaks of hundreds of runs pass; planted bugs are caught. |
| Two windows on one PC | `windows/src/net_game.rs`, `scripts\net_local.bat` | Works over localhost UDP. Fixed roster (one player a window), straight into a round, skins by player number. |
| Dev tools | console `net`, `net_lag`, `net_outage`, `net_bot`, `net_outcomes`, `net_hops`; F2 status line, F3 lag presets; `cargo g` | Done. |
| Presentation | `NetGame::show`, `PlayerLocal::smooth_late_hops` | Movement predicted; outcomes (alive, round ends, winners) from the complete frame; late remote hops smoothed. |
| Measurements | `scripts/rollback_sweep.py`, table in `docs/rollback.md` | What a player would see corrected, by one-way delay. |

To play: `cargo g` (builds), then `scripts\net_local.bat` (you on arrows, a bot in window 1; `pad` for two
people). In the game, backtick opens the console; `net_lag 50` sets 50ms each way.

## What testing has shown

- 50ms one way "looks roughly good" (playing against a bot). The winner announcement flashing up wrongly was
  found and fixed: outcomes now wait for the complete frame (about one one-way trip, 3 frames at 50ms).
- Remote hops are always seen late: two thirds through at 60ms, a whole hop at 100ms. Past about 100ms one way
  the 8 frame prediction window stalls the game.
- A dropped peer freezes everyone until the coordinator's timeout (30s in `--net` windows, 3s by default).

## Reactions (branch `reactions`)

The answer to "when do effects commit": effects are reactions fed consecutive simulation frames by one driver
(`windows/src/reactions.rs`): a certain pass over complete frames (each once, in order), and a speculative pass
(predicted frames, fired once by key) for a window's own hops. Moved so far: hops (sound, dust), deaths (corpse,
sound, shake), the round's end (winner announcement). Across a round changeover everything is drawn from the
complete frame. Checked: local game state identical (captures differ only in hop dust), two windows behave, and
the harness checks every peer's certain pass sees exactly the reference run's events.

Concerns from the review, in the order I'd tackle them:

1. Small fixes: the round-start `reset()` of `created_corpse` should be a reaction too; the driver's
   `std::mem::replace` borrow workaround and closures (`find(|x| ...)`) should go; the speculative pass should
   loop over a list of speculative reactions, not call hops by name.
2. The drawn state is a composite (predicted positions with complete rules) read through
   `timeline.top_state()` in about 12 places that can't tell which is which. Replace with explicit
   `client.view()` / `client.complete()`.
3. Half the effects still diff ticks: lobby and round transitions (`StateTransition`), countdown numbers and "go",
   crowns, outfit switching (also client-only state). Move them to reactions.
4. "What counts as an event" exists twice (the client's reactions and the harness's `frame_events`). Decide
   whether core emits per-frame events (one definition for client, harness and functional test JSON), or the
   client keeps diffing.
5. Chained hops (land and hop again the same frame) get no sound or dust (as before; now visible).

## Decisions waiting on you

From `docs/next-steps.md` ("Online play (rollback): decisions needed") and since:

- Rollback, or Remote Play only, for the festival. (So far rollback at 50ms looks roughly good.)
- The "when to commit to UI" rule: movement predicted, outcomes once certain. Agreed in discussion; your own death
  waits too (a push can save you).
- Where events come from: core-emitted or diffed (point 4 above). To discuss.
- Late speculative effects: a system for delaying or skipping them, to design carefully.
- Round changeover: a transition, and no scene change until it's certain (the rule's in; the transition isn't).
- Later: skins as game state, the online lobby (drowning removes a toad for good today), input delay, the
  prediction window, disconnect timeout and host migration, pausing, Steam transport, the lobby river `@FIXME`.

## Next steps (suggested)

1. On `reactions`: the small fixes (1), then `view()`/`complete()` (2), then the remaining transitions (3), with
   the events decision (4). Merge into `main` once the local game's captures are explained and the soaks pass.
2. Then the online lobby: machines joining through `Hello` instead of a fixed roster (the session supports it),
   skins in the game state, what drowning does online.
3. Then Steam networking for real games between machines.
