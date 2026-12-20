# Flies (minigame test)

Status: a test on the `flies` branch, entered only from the console. The first minigame; it's how the player state
model (`PlayerState::score`, `PlayerState::minigame`) and a minigame's phases fit into the game.

## The game

Toads in a small walled arena fight over one prize, the golden fly, with their tongues. Whoever holds it when the
45 seconds are up wins. If nobody does, it's OVERTIME, and the first to take it wins. Flies wander about, and each one
eaten makes its toad's tongue a tile longer: the second thing to go for. Then the results for a few seconds, and the
lobby.

- **Moving** is the race's: hops, pushes, blocking, all unchanged. Only the tongue is new. Nobody dies (no cars or
  rivers yet).
- **The tongue** points the way the toad last hopped and grows while they stand still: nothing for
  `tongue_delay_ticks`, then it reaches tile n `tongue_step_ticks * n ^ tongue_step_exponent` ticks after that (an
  exponent below 1 speeds it up as it goes out). It goes back in when they move. With `tongue_retract_at_max` it goes out
  once a stop: at full reach it stays out for `tongue_hold_ticks`, then goes back in, and once it's back in
  (that way, or after a yank or a grab) it stays in till they've moved (`FliesPlayer::tongue_spent`). With
  `tongue_out_on_landing`, it starts going out during a move, `tongue_move_delay_ticks` after the press (a move counts
  as a hop: `HOP_TICKS`, 8), at its usual pace, so a toad can land with it out already (`tongue_start_frame`); the
  client draws it growing over their hop, up to its first tile, but it only counts once they've landed. The delay then
  only applies to standing still without having moved: the start of the game. Reach is `base_reach` (2) and a tile for each fly eaten,
  up to `max_reach` (5); the prize's holder only `base_reach` (`holder_base_reach`), so a toad that's eaten a lot is
  easier to take it from.
- **What its tip reaches** (then it goes back in):
  - a wall or pillar, two tiles off or more: the toad is **yanked** along it to the wall (a grapple);
  - another toad standing still, two tiles off or more: **they're yanked** to the tile in front of the toad. Two
    toads reaching each other at once are both yanked, half way each. A toad mid-hop stops the tongue short; once
    they land, if they're still in its way, they're yanked;
  - the prize (but their own): they **take it**, and it comes to the tile in front of them.

  Right in front (one tile off) there's no room to pull: a wall or toad there just stops the tongue. A yank is one
  move of `yank_ticks` (a hop's time) however far, stopping short if someone's moved into the way.
- **Flies** on a toad's tongue or under their body are eaten. They step to a random free neighbouring tile every 0.5
  to 1.5 seconds, never onto toads or other flies. While there are fewer than 3, each tick tries 8 random tiles of the
  arena for a new one: the first free one at least 3 steps from every toad.
- **The prize** starts loose in the middle. It trails its holder: as they move, it goes to the tile behind them (for a
  yank, the tile before where they end up). Only another toad's tongue takes it from its holder, and not for
  `prize_grace_ticks` (half a second) after it was taken. Loose, stepping onto it takes it too. A holder who leaves
  drops it where it is.

## Trying it

In the lobby, with players joined: `flies [players]` in the console (local games only). With a number it first joins
players on arrows, wasd, pad0.. until there are that many, like `start_round`. Scene `flies` (`goto flies`,
`play flies`, marks `go`, `take`, `yank`, `steal`, `end`): two toads, one takes the prize, the other yanks them off it
then goes round and steals it. `python windows/tests/scenes/scenes.py run flies`.

## Numbers

Tuned in `windows/config/minigames.ini` (`[FliesConfig]`, a core config in `core/src/flies.rs`, registered in
`core/src/config.rs` as Crunda does), with a comment on each, and read live like any config: edits apply at once (the
clock's length and the countdown's when the next one starts). They're the simulation's, so tune them in local games
only. Core tests use the defaults (`FliesConfig::default()`), but for `core/tests/flies_tongue.rs` (its own test
binary, so it can set its own: a delay, an exponent, retracting); the functional test `test_flies` plays the scene
with the ini as it is, and its timings expect the defaults.

| | |
|---|---|
| `game_ticks`, `countdown_ticks`, `end_ticks` | 45s, 3s, 4s |
| `base_reach`, `max_reach` | 2 tiles, 5 tiles (`MAX_TONGUE`, 10, at most) |
| `tongue_delay_ticks`, `tongue_step_ticks`, `tongue_step_exponent` | 0, 10, 1: a tile every 10 ticks |
| `tongue_retract_at_max`, `tongue_hold_ticks` | false: it stays out till they move (on: once a stop, held at full reach 10 ticks) |
| `tongue_out_on_landing`, `tongue_move_delay_ticks` | false: it starts growing when they land (on: from the press, plus 0) |
| `holder_base_reach` | true: the holder's tongue is base_reach |
| `yank_ticks` | 7 (a hop's time, however far) |
| `prize_grace_ticks` | 30 |
| `fly_count` | 3 about at once (`MAX_FLIES`, 8, at most) |
| `spawn_tries`, `spawn_min_distance` | 8 tries a tick, 3 steps from every toad |
| `fly_step_ticks`, `fly_wait_min_ticks`, `fly_wait_max_ticks` | a step takes 10 ticks; 30 to 90 between steps |

The arena's layout isn't tunable (it's the map: `core/src/map/mod.rs`), nor where toads start or the prize starts
(`START_TILES`, `PRIZE_START` in `core/src/flies.rs`).

The arena: an 11 by 11 room (`ARENA_LEFT..=ARENA_RIGHT`, `ARENA_TOP..=ARENA_BOTTOM` in `core/src/map/mod.rs`: x 4 to
14, y 5 to 15, so the walls are 4 tiles thick on the left and top and 5 on the right and bottom), with four single-tile
pillars two tiles diagonally from the middle (`ARENA_PILLARS`), something to grapple to. Toads start on `START_TILES`
(in from the corners, then the middles of the sides, facing in), all the same distance from the prize (`PRIZE_START`,
the middle tile).

## How it fits

- **Core** (`core/src/flies.rs`): the phases `FliesWarmup`, `Flies` (`FliesState`: the clock, overtime, the flies,
  the `Prize`) and `FliesEnd` in `CrossyRulesetFST`; players can't move in the countdown or results
  (`players_can_move`). Each tick of the game, after the players step: every toad's `tongue` is worked out from the
  state as it is, flies are eaten, the loose prize is stepped onto, then what the tongues hit is acted on in bucket
  order (a toad yanked earlier in the tick has no tongue any more), the prize follows its holder, the flies move and
  spawn, then the clock. A yank is a `MovingState` straight to its end tile (`pushed_by` the toad yanking, or None for
  a wall), so the client draws it like any move. Per player: `PlayerState::facing` (every game), `score` (flies
  eaten), `minigame` (`MinigamePlayer::Flies`: when the tongue started growing, and the yank under way, for drawing
  it). The tongue started growing when they came to a stop (`PlayerState::step`); that and `facing` are the only
  changes to the race's step. Events `FlyCaught`, `PrizeTaken`, `Yanked`, `Overtime`, and the race's `Countdown`,
  `RoundStarted`, `RoundEnded` (the winner) and `BackToLobby`.
- **Map**: the arena is a round of its own (`ARENA_ROUND_ID`, rows of `RowType::Arena`), which the flies phases
  report as their round, with a fixed screen (screen_y 0), so the camera stays still.
- **Client**: tongues (going out smoothly between whole tiles, `tongue_progress`, and over a hop with
  `tongue_out_on_landing`; the tongue doing a yank: on the wall, or from the toad yanking), the flies and the prize (a
  bigger golden fly, gliding from tile to tile, on a leash in its holder's colour) drawn from the view
  (`Client::draw_flies_world`); flies eaten, the holder's golden pip, the clock and OVERTIME from the committed state
  (`draw_flies_hud`); the arena's walls as trees only next to the room; reactions to flies eaten, the prize taken and
  yanks (dust, a sound, a shake for the prize); no props in the arena (`PropScene::Arena`). Placeholder art: drawn in
  code.
- **Test JSON**: events `fly`, `prize` (`from`: who had it), `yank` (`by`: who, null for a wall; `from`, `to`) and
  `overtime`, also marks; players' `score`; how many flies are about.
- **Online**: it's all game state, so it should roll back like the rest; not tried yet (the command is local only:
  starting it online needs it to be an input).

## Not yet

- Road and river rows in the arena: dying would be a setback (out for a moment, back at a start tile with the tongue
  upgrades gone, dropping the prize where they died, or back in the middle if that's road or river); yanking someone
  into traffic.
- Bots: they stand still (their tongues still grow). They'd need a goal field (the prize, its holder's back, flies),
  a tongue test in the search and replanning when things move (`BotGoal { Climb, Flies }`).
- A rollback harness scenario, and starting it online.
- Art: flies, the prize, tongues (and the tongue going back in: it vanishes at once now).
- To watch for in play: everyone ignoring the prize till the end and rushing it (if so: a total time held instead of
  holding at the end); yanks feeling too fast or slow (`yank_ticks`); grace too short (the prize going back and forth).
