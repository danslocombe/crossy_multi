# Flies (minigame test)

Status: a test on the `flies` branch, entered only from the console. The first minigame; it's how the player state
model (`PlayerState::score`, `PlayerState::minigame`) and a minigame's phases fit into the game.

## The game

Toads in a walled arena catch flies with their tongues. Flies wander between neighbouring tiles; a few are about at
once, appearing away from the toads. After 45 seconds the most caught wins. A tie: a golden fly appears in the middle
and doesn't move; only the tied can catch it, and whoever does wins. Then the results for a few seconds, and the lobby.

- **Moving** is the race's: hops, pushes, blocking. Nobody dies (there are no cars or rivers).
- **The tongue** points the way the toad last hopped, up to 3 tiles, stopping at walls and toads. Two ways to try:
  - **flick** (default): a hop that turns flicks it out (from the tile hopped to), then it pulls back in.
  - **stand**: it grows a tile at a time while the toad stands still, and goes back in when they move.
- **block**: tongues are obstacles to other toads (they can't hop or be pushed onto them). Off by default.
- **Catching**: a fly on a tile the tongue covers, or the toad's own tile, is caught (a point).
- **Flies** step to a random free neighbouring tile every 0.5 to 1.5 seconds. They don't step onto toads or other
  flies. While there are fewer than 3, each tick tries 8 random tiles for a new one: the first free one at least 4
  steps from every toad.

## Trying it

In the lobby, with players joined: `flies [players] [flick|stand] [block]` in the console (local games only). With a
number it first joins players on arrows, wasd, pad0.. until there are that many, like `start_round`. For example
`flies 2 stand block`. Scene `flies` (`goto flies`, `play flies`); `python windows/tests/scenes/scenes.py run flies`.

## Numbers

All in `core/src/flies.rs` (core constants: they're the simulation, so not config):

| | |
|---|---|
| `GAME_TICKS`, `COUNTDOWN_TICKS`, `END_TICKS` | 45s, 3s, 4s |
| `FLY_COUNT`, `MAX_FLIES` | 3 about at once (room for the golden one) |
| `SPAWN_TRIES`, `SPAWN_MIN_DISTANCE` | 8 tries a tick, 4 steps from every toad |
| `FLY_STEP_TICKS`, `FLY_WAIT_TICKS` | a step takes 10 ticks; 30 to 90 between steps |
| `TONGUE_REACH` | 3 tiles |
| `FLICK_OUT_TICKS`, `FLICK_HOLD_TICKS`, `FLICK_BACK_TICKS` | 6, 4, 6 |
| `STAND_TICKS_PER_TILE` | 15 |

The arena: the screen (20 by 20), walls round it and four 2x2 blocks (`ARENA_BLOCKS` in `core/src/map/mod.rs`);
toads start on `START_TILES`, the golden fly at `GOLDEN_TILE`.

## How it fits

- **Core** (`core/src/flies.rs`): the phases `FliesWarmup`, `Flies` (`FliesState`: the rules, the clock, the flies,
  the golden fly's score) and `FliesEnd` in `CrossyRulesetFST`; players can't move in the countdown or results
  (`players_can_move`). Per player: `PlayerState::facing` (every game), `score` (minigames), `minigame`
  (`MinigamePlayer::Flies`: when the tongue flicked, when they stopped). Events `FlyCaught` and `GoldenFly`, and the
  race's `Countdown`, `RoundStarted`, `RoundEnded` (the winner) and `BackToLobby`.
- **Map**: the arena is a round of its own (`ARENA_ROUND_ID`, rows of `RowType::Arena`), which the flies phases
  report as their round, with a fixed screen (screen_y 0), so the camera stays still.
- **Client**: flies and tongues drawn from the view (`Client::draw_flies_world`), scores and the clock along the top
  wall and "GOLDEN FLY" from the committed state (`draw_flies_hud`); reactions to catches (dust in the toad's colour,
  a sound) and the golden fly; no props in the arena (`PropScene::Arena`). Placeholder art: drawn in code.
- **Online**: it's all game state, so it should roll back like the rest; not tried yet (the command is local only:
  starting it online needs it to be an input).

## Not yet

- Bots: they stand still. They'd need a goal field from the flies, a catch test and replanning when flies move
  (`BotGoal { Climb, Flies }`).
- A rollback harness scenario, and starting it online.
- Art: flies, the golden fly, tongues.
