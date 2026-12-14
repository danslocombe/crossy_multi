# Players: joins, ids and skins through core

Working plan, December 2026. Where it fits: `docs/online-status.md`, "Next steps".

Goal: every player, local, remote or bot, comes and goes through core's simulation, up to 8 in total from any
mix of machines, with nothing a client can mispredict on screen.

## Decided

- **A player's id is its owner**: `peer * 8 + slot`, one byte. Core never splits it, so it knows nothing about
  peers. Inputs for owner k drive player k: no routing table.
- **8 players at most**, hard-coded in core, from anywhere, bots included. A join when full is refused.
- **`PlayerIdMap` keeps 8 stable buckets** of `(PlayerId, value)`: lookup scans them, a newcomer takes the first
  free bucket, iteration is in bucket order. That keeps today's "who steps first" (it decides simultaneous pushes).
  Bots, `reset_positions` and the hop sound use the bucket index where they now use the id.
- **Joins are inputs** carrying `(t0, owner)`, applied on `t0`. Same-frame joins go in an order sorted by a hash
  of `(t0, owner)` (fair: the host doesn't win ties). Core picks the joiner's skin (one nobody has) and spawn spot,
  seeded by `(t0, owner)`.
- **New players are drawn only once their join frame is committed**: everything a join decides comes from the
  state at `t0`, final once `t0` is committed, so no one sees a skin, id or spot change. Until then the joining
  machine swallows that slot's presses (they'd move an invisible player). Local games: committed is the present,
  so nothing changes.
- **Skins are game state**: a small `Copy` id in `PlayerState` (room for more later). Outfit switchers become
  lobby objects in core.
- **Bots are slots**: they join and press through the same inputs as devices, with a bot flag in the join (for the
  antenna on other machines).
- **Lobby drowning removes the player**, deliberately (drops an AFK player, rerolls a skin): it frees the owner
  and the client unbinds the device.
- **Up to 8 slots per machine** (`MAX_LOCAL_PLAYERS` from 4 to 8).

## Steps

1. **Ids are owners.** `PlayerId` = owner, `PlayerIdMap` as 8 buckets, `MAX_PLAYERS = 8`, core's inputs keyed by
   owner, the rollback `Roster` removed. Joins still work as today. Check: scene states identical but for
   `player_id`; captures differ only where randomness is seeded by id (re-record); harness soaks pass.
2. **Joins and leaves through core**, local games first. Join requests, skin and spawn in core, `Joined` and `Left`
   events. `create_player`, `Timeline::add_player`, `GameState::add_player` removed; player entities come from one
   rule (a player in the committed state without one gets one). Bots and console commands (`add_player`,
   `add_bot`, `start_round`) join through inputs. Functional tests and recordings still pass.
3. **Networked joining from the lobby.** Machines join the session without players; their players join by
   pressing. Presses swallowed until the join is committed. "One of mine" is `id / 8 == my peer` (several local
   players per machine, replacing `NetGame::local_player`). `--net` starts in the lobby.
4. **Outfit switchers in core**: lobby objects, skin changes in the state; the client's own switchers and skin
   changes removed.
5. **The remaining effects onto events**: countdown, "go", round and lobby transitions, crowns, outfit switches.
6. **Steam peer to peer transport** (see `docs/online-status.md`).
7. **Online decisions**: pausing, disconnects, host migration, input delay, prediction window.

Steps 1-4 in order (each makes the next smaller); 5 anywhere; 6 after 3.

## Open, small

- The lobby river during the winner screen: block the hop, or drown? (No longer crashes; `winner_raft`.)
- Drop `net_hops smooth` and `raw` (constant length hops replaced them).
- Commented-out experiments in progress (fish drawing, dust colours).
