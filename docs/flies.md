# Flies (minigame test)

Status: a test on the `flies` branch, entered only from the console. The first minigame; it's how the player state
model (`PlayerState::score`, `PlayerState::minigame`) and a minigame's phases fit into the game.

## The game

Toads in a small walled arena fight over one prize, the golden fly, with their tongues. Whoever holds it when the
30 seconds are up wins. If nobody does, it's OVERTIME, and the first to take it wins. Flies wander about, and each one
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
  - the prize (but their own): they **take it**, and it comes to the tile in front of them;
  - a fly: it stops there and **eats it** (the catch cuts it short: anything further along is out of reach).

  Right in front (one tile off) there's no room to pull: a wall or toad there just stops the tongue. A yank is one
  move of `yank_ticks` (a hop's time) however far, stopping short if someone's moved into the way.
- **Flies** a tongue reaches or a toad's body is on are eaten. They step to a random free neighbouring tile every 0.5
  to 1.5 seconds, never onto toads or other flies. While there are fewer than 3, each tick tries 8 random tiles of the
  arena for a new one: the first free one at least 3 steps from every toad.
- **The prize** starts loose in the middle. It trails its holder: as they move, it goes to the tile behind them (for a
  yank, the tile before where they end up). Only another toad's tongue takes it from its holder, and not for
  `prize_grace_ticks` (half a second) after it was taken. Loose, stepping onto it takes it too. A holder who leaves
  drops it where it is.

## Trying it

In the lobby, with players joined: `flies [players] [bots]` in the console (local games only). With a number it first
joins players on arrows, wasd, pad0.. until there are that many, like `start_round`, then that many bots: `flies 1 3`
is you on the arrows against three bots. Scene `flies` (`goto flies`, `play flies`, marks `go`, `take`, `yank`,
`steal`, `end`): two toads, one takes the prize, the other yanks them off it then goes round and steals it. Scene
`flies_bots` (marks `countdown`, `first_take`, `first_fly`, `second_fly`, `third_fly`, `first_steal`, `last_seconds`): an idle p1 and three bots, a whole game.
`python windows/tests/scenes/scenes.py run flies`; `python windows/tests/functional/rt.py flies_bots` lists what the bots
did (their flies events are in the test JSON with `controller` null and `player` their id).

## Bots

`core/src/bot/flies.rs`, run by `BotSearch::think` in the flies phases (so `add_bot` bots play it too). Much simpler
than the race's search, since the arena is small and nothing kills: a breadth-first search over (tile, facing), a hop
from a tile reaching its neighbour facing that way, walls and other toads (where they stand and hop to) in the way.

- **Hunting:** to the nearest (tile, facing) whose tongue line reaches the prize (another's, or loose: stepping onto it
  counts too) or a fly, past nothing in the way, then stand there for the tongue to go out. A fly only while its tongue
  can still grow, and only if it's nearer than the prize by more than the bot's greed (0 to 4 hops, its own). With a
  spent tongue (`tongue_retract_at_max`) where it stands is no use, so it goes to the next place.
- **Holding the prize:** it flees a hop at a time: of staying and each open hop, the least threat (others near it and
  near the prize, which trails to the tile it leaves, the nearer the more; more for a toad whose tongue line the prize
  would be in, within a tile of its reach).
- **Nothing to go for:** a random hop now and then.
- It waits its hop gap after landing, as in the race (`bots.ini`'s `hop_gap`). Its tongue grows during those pauses
  too, so it gets yanked by walls like anyone. It doesn't yank on purpose.

Test: `bots_play_for_the_prize_and_eat_flies` (four bots, a whole game: the prize taken and stolen, flies eaten, a
winner, the same twice).

## Numbers

Tuned in `windows/config/minigames.ini` (`[FliesConfig]`, a core config in `core/src/flies.rs`, registered in
`core/src/config.rs` as Crunda does), with a comment on each, and read live like any config: edits apply at once (the
clock's length and the countdown's when the next one starts). They're the simulation's, so tune them in local games
only. Core tests use the defaults (`FliesConfig::default()`), but for `core/tests/flies_tongue.rs` (its own test
binary, so it can set its own: a delay, an exponent, retracting); the functional test `test_flies` plays the scene
with the ini as it is, and its timings expect the defaults.

| | |
|---|---|
| `game_ticks`, `countdown_ticks`, `end_ticks` | 30s, 3s, 4s |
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

The arena's layout, where toads start and where the prize starts aren't in config: they're the arena's picture
(`ARENA_LAYOUT` in `core/src/map/arena.rs`, below).

The arena is a picture: `ARENA_LAYOUT` in `core/src/map/arena.rs`, a character a tile, a row of 20 for each row from
the top of the screen (y 0) to the bottom of the level (y 20, just off the screen). `#` wall, `.` floor, `o` pillar (a
wall in the room, something to grapple to), `~` river (a whole row: `LobbyRiver`, water with no logs, the raft being only
in the lobby's state; scenery, as the walls keep everyone out), `*` where the prize starts, `1` to `8` where players
start, by bucket (more players go round again), each facing the prize (the longer way to it; up or down if even). It's
read once (`arena_layout`) into each row's blocked tiles and whether it's river (the map's rows: `generate_arena`), the
room (the box round every floor tile), the prize and the starts. The client puts its scenery round the room: stands a tile
out from its side walls with crowds above and below them, grass in it, trees on the walls next to it (any blocked tile
next to floor), bunting over the river's bank (`bunting_y` in `entities.ini`: pixels, so it moves with the river by
hand). It's code (a bad picture asserts; `core/src/map/arena/tests.rs`), and the map makes the arena once, so changing it
needs a rebuild. The map carries its arena's layout (`Map::arena_layout`, `ARENA_LAYOUT`'s unless `set_arena_layout`
says otherwise), and flies and the client read it from there.

To try a picture without rebuilding: put it in a file (the same characters, a line a row, lines starting `//` left
out: `arena::read_text`, which says what's wrong with a bad one instead of asserting) and in the lobby's console
`arena <file>` (the path from where the game runs), then `flies`; `arena` on its own goes back to `ARENA_LAYOUT`.

**The tests' arena** is `core/tests/arenas/test.txt` (the arena as it was in December: a 10 by 12 room, four
pillars, the starts round the prize at (9, 10)), so redrawing `ARENA_LAYOUT` never breaks them: core's unit tests and
`core/tests/flies_tongue.rs` read it in (`include_str!`), and the `flies` scene plays it (`command arena
core/tests/arenas/test.txt`). Change it and they change with it. (The scene does still play `minigames.ini` as it
is.)

Now: a room 10 wide and 12 tall in the middle of the screen (x 5 to 14, y 4 to 15; walls five tiles thick either side,
where the stands are, and four above and below), four pillars two tiles diagonally from the prize at (9, 10), the starts
in from the corners then the middles of the sides, and the river from row 17 down. With no middle tile, everything's
laid out round (9, 10), half a tile left and down of the room's middle, so everyone's as far from the prize.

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
  changes to the race's step. Events `FlyCaught`, `PrizeTaken`, `Yanked`, `Overtime`, `FliesClock` (the clock's seconds changing), and the race's `Countdown`,
  `RoundStarted`, `RoundEnded` (the winner) and `BackToLobby`.
- **Map**: the arena is a round of its own (`ARENA_ROUND_ID`, rows of `RowType::Arena`), which the flies phases
  report as their round, with a fixed screen (screen_y 0), so the camera stays still.
- **Client**: tongues (going out smoothly between whole tiles, `tongue_progress`, and over a hop with
  `tongue_out_on_landing`; reeling back in after catching something or the hold at full reach, a fly on the tip if it
  caught one: drawn only, from `FliesPlayer::retract`, at `tongue_retract_ticks_per_tile` in `ui.ini`, as the game has it
  in at once; the tongue doing a yank: on the wall, or from the toad yanking), a marker over the prize (a
  yellow arrow bobbing over it, pointing down, from the countdown on: what to go for), the clock (big, at the top
  middle, red in the last 10 seconds, beeping and swelling each of the last 5: core's `FliesClock` event; the look is
  `FliesHudConfig` in `ui.ini`), the flies and the prize (a
  bigger golden fly, gliding from tile to tile, on a leash in its holder's colour) drawn from the view
  (`Client::draw_flies_world`); the clock and OVERTIME from the committed state
  (`draw_flies_hud`); the arena's walls as trees only next to the room; reactions to flies eaten, the prize taken and
  yanks (dust, a sound, a shake for the prize); the race's stands down the sides, a tile out from the walls (each hanging a tile off the screen), with spectators on their steps and more standing above and below them (`PropScene::Arena`, `PropController::create_arena_crowd`, `arena_crowd_chance`), a little foliage in the room and on the grass round it and a few of the race's grass bushes in the room (swept by players; `arena_patch_chance` in `GrassConfig`), bunting across the bottom over the river's bank, which the river reflects (`draw_arena_bunting`, also in the reflection prepass, upside down about the river's top; foliage and bunting in `PropsConfig`, `entities.ini`), and a glow behind the prize on the bloom layer (`prize_glow_*` in `BloomConfig`, `rendering.ini`). The HUD is only the clock at the top, inside the ~6 pixels the window crops off the top and bottom (no scores: the tongue's length shows the flies eaten, the marker and the leash who holds the prize). Placeholder art: drawn in
  code.
- **Test JSON**: events `fly`, `prize` (`from`: who had it), `yank` (`by`: who, null for a wall; `from`, `to`) and
  `overtime`, also marks; players' `score`; how many flies are about.
- **Online**: it's all game state, so it should roll back like the rest; not tried yet (the command is local only:
  starting it online needs it to be an input).

## Not yet

- Road and river rows in the arena: dying would be a setback (out for a moment, back at a start tile with the tongue
  upgrades gone, dropping the prize where they died, or back in the middle if that's road or river); yanking someone
  into traffic.
- Bots that yank on purpose (to grapple across the arena, or pull a hunter away), and that know the prize will be
  stealable when its grace runs out.
- A rollback harness scenario, and starting it online.
- Art: flies, the prize, tongues (all drawn in code).
- To watch for in play: everyone ignoring the prize till the end and rushing it (if so: a total time held instead of
  holding at the end); yanks feeling too fast or slow (`yank_ticks`); grace too short (the prize going back and forth).
