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
- **Everything about a player is on their `PlayerState`**, so it comes and goes with them: what they are (id,
  skin, bot), their body (pos, move state, cooldown: always valid, in every phase) and where they stand in the rules
  (`play`, `wins`, set by the rules at changes of phase). The rules (`CrossyRulesetFST`) hold only what's about the
  game as a whole: phase, timers, round, `screen_y`, the raft, switchers. No per-player maps beside the players
  (they were the audit's bugs: maps out of step, absence read as "not in game"). A minigame's per-player data
  will be one more field (an enum by mode, when there's a second mode), its shared data in its phase.
- **`PlayState { Waiting, Playing, Out }`**, for every mode: `Waiting` joined after the lineup (or lost, on the
  winner screen), `Playing` in the round, `Out` knocked out of it. Only `Playing` bodies are on the board (move,
  block, push, are pushed, keep the screen up, win). Modes without knock-outs never set `Out`.

## Steps

1. ~~**Ids are owners.**~~ Done. `PlayerId` = owner (`crossy_rollback::player_id(peer, slot)`, `p * 8 + s`; a
   local game's players are peer 0's slots), `PlayerIdMap` as 8 stable buckets (`bucket_of`; iteration, the start
   line, the hop sound and bots' "who steps before me" by bucket), `MAX_PLAYERS = 8` (joins refused when full),
   `MAX_LOCAL_PLAYERS = 8`. Core's inputs were already by id, so by owner. The `Roster` is now only how many players
   each machine brings (until step 3). Checked: with id-seeded randomness offset by one (the old local ids), every
   scene's states and events identical but for `player_id` and 316 captures pixel-identical; with the new ids,
   only hop dust, drowning bubbles and the bot scenes' bots (their randomness is seeded by id) differ. Soaks: 290
   runs, including 4 machines with 2 players each.
2. ~~**Joins and leaves through core**~~ Done, local games first. A join is an input (`Join { player, bot }`),
   applied on its frame in an order hashed from the frame and id, refused when full; core picks the skin (one
   nobody has; `PlayerState::skin`, `core/src/skin.rs`) and a free tile of the lobby's spawn square, seeded by
   `(frame, id)`; `Joined` and `Left` events (lobby drowning: `Death`, then `Left`). The client's `create_player`,
   `Timeline::add_player` and `Sim::add_player` are gone (`GameState::add_player` stays, for building start states);
   the input controller binds devices and bots to free slots and asks for joins (`PlayerInputController::join`,
   `add_bot`, `add_player`, pending joins for the next tick), and unbinds whatever drove a player that's gone; player
   entities come from one rule (`Client::create_player_entities`: everyone in the committed state, skin from the
   state, an antenna for bots; removed when gone from the committed state); join effects are a reaction to
   `Joined`. Checked: scenes that start in a round identical but for skins, and the start line's order when
   several join on the same tick. The new spawn spots broke the recording `recorded_3_0` (re-record: `docs/todo.md`;
   `bot_game` stands in) and moved `lobby_raft_start`'s players (re-scripted).
3. ~~**Networked joining from the lobby.**~~ Done. The rollback `Roster` is gone (`SessionConfig::peer_count`):
   machines join the session without players, and their players join by asking (`PeerInput::join`, in the slot's
   3 bits of the encoding; a joining slot presses nothing that frame). `Session::join_frame(slot)`; `NetGame::tick`
   sends nothing for a slot until its join is committed, and reports joins turned away and players gone, so the
   input controller (on this window's peer's slots, `PlayerInputController::peer`) frees their devices. "One of
   mine" is `peer_of(id)` (`NetGame::is_local`; replaces `NetGame::local_player`). `--net` starts in the lobby;
   `--net-round` goes straight into a round once enough have joined (the lobby bypass now waits for
   `minimum_players`; bots can't board the raft yet, so the bot scripts and tests use it); `--net-device` is the
   one device that joins in a window. Two desyncs found and fixed on the way (a join and a press in one slot, kept
   locally but not sent). Checked: the session and harness tests (every harness player now joins by asking; 180
   soak runs), the loopback tests, two real windows, and `net_two_local` (two players in one window against a
   bot).
4. ~~**Outfit switchers in core**~~ Done. The lobby's state holds up to 4 (`CrossyRulesetFST::Lobby::switchers`,
   `OutfitSwitcher { pos, skin }`): one appears now and then (a 0.2% chance a lobby tick with players in it, a core
   constant now, no longer `PropsConfig`) on a free tile with a skin no player has and no switcher offers; a player
   standing on one takes its skin (`PlayerState::skin`) and it goes (`SkinChanged`). Joiners' skins avoid
   switchers' too. The client's switcher entities mirror the committed state (`sync_outfit_switchers`), a player's
   skin follows it, the greeting and shake are a reaction to `SkinChanged`, and the test JSON's `skin` events come
   from it; `create_outfit_switchers` and `Skin::rand_not_overlapping` are gone, and the `skin` console command
   sets the state (local games only). Checked: core tests (a pickup; 20000 lobby ticks of switchers on free tiles
   with skins nobody has), scene `outfit_switch` (p1 walks onto a Wosh and takes it), all tests, 100 soak runs.
   Lobby scenes' switchers appear at other times and places than before (core's randomness).
5. ~~**The remaining effects onto events**~~ Done. Core emits `Countdown { seconds_left }` (2, 1, 0) in a round's
   warmup; the countdown numbers, "go" (`RoundStarted`), the intro sound and the lobby leaving and returning
   effects (`RoundCountdown`, `BackToLobby`), the champion screen (`GameWon`) and players' resets (which bring
   back the crowns) are reactions (`BigTextController::countdown`, `go`, `intro`, `champion`); `BigTextController`
   and `Client::tick` no longer compare states for them. Props and the camera still use `StateTransition` (scene
   rebuilds, from committed states). Checked: captures identical through countdowns, rounds, the champion screen
   and the lobby, except "go" no longer shows at the start of `start_round` scenes (it fast-forwards past the
   round's start: the old code showed it because it hadn't seen anything yet); a core test of the countdown's
   events.
6. ~~**Play state on the player**~~ Done. `PlayerState::play` (`PlayState`) and `wins` replace the rules'
   `alive_states` and `win_counts` (and `get_player_alive`, `winner_counts`, `remove_player`; `PlayerIdMap`'s
   `seed_from`, `seed_missing` and `intersect`, which kept them in step). A joiner's play is the phase's
   (`CrossyRulesetFST::joiner_play`: `Playing` in the lobby, `Waiting` in a game); the lineup (countdown) and "go"
   set everyone `Playing`; a death sets `Out`; the winner screen the winner `Playing`, the rest `Waiting`
   (`set_winner_screen_play`, also the `win` console command); wins go to 0 when a game starts and ends.
   `GameState::is_playing(id)`. The test JSON's `alive` is `play` (`Waiting`, `Playing`, `Out`). Checked: every
   scene's states and events identical (old names mapped), captures identical, core, rollback and harness tests,
   functional tests, 180 soak runs.
7. ~~**Audit fixes on top**~~ Done (`docs/code-audit.md` 1-3, 5, 6).
   - Pushes: `PlayerState::push_destination` is where a push moves a player (on from where they are, or from
     their hop's target past halfway, if the map allows and nobody's there); `StepContext::can_push` and `push`
     both use it. `StepContext::occupied` (was `space_occupied_with_player`) counts only `Playing` bodies; bots'
     fidget uses it too. Spawning still avoids everyone (a tile nobody's on). Tests: `core/src/player/tests.rs`
     (both sides of halfway with each tile taken, a waiting player and an out one mid-hop don't block).
   - "Go" leaves play alone: a countdown joiner waits for the next lineup (core test
     `joining_during_the_countdown_waits_for_the_next_lineup`, scene `countdown_join` and its functional test).
   - The client draws a player from committed `play` (`PlayerLocal::is_drawn`; `created_corpse` and `visible`
     are gone; the water's drowning splash watches `play` turning `Out`); a paused window skipped reactions
     (no longer: a networked game goes on behind the menu). A player gone from the game is just removed (after the reactions); the death reaction
     picks bubbles or a corpse by the event's cause, a lobby drowning from the frame before. The test JSON's
     players have `drawn`. Tests: `test_round` (a run-over toad isn't drawn, is again in round 2),
     `test_net` (a stopped machine's player leaves no corpse: it used to).
   - Play changed only where the fixes apply: scenes `long_run` (tick 2165, a push of a player past halfway goes
     through) and `bots` (tick 894, a bot pushes another onto a drowned one's tile, which used to block; the
     last bot then takes longer to cross, so p1 isn't left behind). Two harness scenarios ran out of time for the
     game they wait for (bots shoved each other less, so rounds ran longer; random players got no winner): 180s
     and 240s. Captures of every other scene identical, the lobby drowning's too.
8. **Steam peer to peer transport** (see `docs/online-status.md`).
9. **Online decisions**: pausing, input delay, prediction window, leaving a session (for now a networked game's
   pause menu has no Lobby and `Client::goto_loby_seed` refuses: it restarted the local game under the session,
   audit 4). Decided: no host migration. A machine going: the game goes on if enough players are left, otherwise
   back to the lobby (the countdown, round and cooldown all check). The coordinator going ends the session for the
   others: each falls back to a local game in the lobby (`Client::leave_lost_session`).

Steps 1-4 in order (each makes the next smaller); 5 anywhere; 8 after 3.

## Open, small

In `docs/todo.md`.
