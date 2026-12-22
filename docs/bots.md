# Bots

December 2026. Short status: `docs/bots-status.md`. Bots are players driven by a search instead of a device: `core/src/bot.rs` (the search, in core so it's
deterministic and tested headless), joined in the client with the console's `add_bot [count]`
(`PlayerInputController`, `windows/src/player_local.rs`). Scene `bots`: three bots and an idle p1 on seed `survey0`.

## How a bot thinks

Each tick a bot's player is standing still (a hop can't be changed once started), `BotSearch::think` returns its
input:

- **Follow the plan** if it still holds: the bot is exactly where the plan expected at this tick, the screen hasn't
  risen past what it expected, and no other player within `REPLAN_NEAR_ROWS` rows has moved since it was made. Cars
  and logs are a function of time, so the search saw them exactly; only other players make a plan go stale.
- **Otherwise search** (A*, weighted). Nodes are the bot standing still at a tick, keyed on (position, tick); edges
  wait one tick or hop (nine ticks, eight more per tile slid on ice), stepping the bot's `PlayerState` with the same
  `PlayerState::step` and `should_kill` as the simulation at future ticks, other players frozen where they are. An
  edge that dies on any tick is dropped. A hop whose landing (known after its first tick) was already reached as
  cheaply isn't stepped further.
- **Goal**: reached the first safe row past the next road or river (or, with none within `climb_rows`, climbed
  `climb_rows`: one hazard at a time; asking for 8 rows meant two rivers' worth of logs in one plan, which ran out of
  budget) or reached `horizon_ticks`, standing on safe ground (not a road or river, so it plans whole crossings) where standing `safe_wait_ticks` more doesn't kill it. Out of budget (`node_budget`), it heads for
  the node that got furthest (lowest h), preferring ones it could stand at, and among those the latest (so the plan
  lasts). The path to the chosen node is kept as the plan.

## Scoring (`BotParams`, sixteenths of a tick)

Lower is better. g, so far: every tick 16; ticks on roads and rivers `exposure_per_tick` more; ticks within
`bottom_rows` of the kill line at the bottom `bottom_per_tick` more per row; each push of another player `push_cost`
(bots are polite); ticks on a road or river next to a player with a lower id `crowd_per_tick` (bots give way to lower
ids, humans usually, and to each other in order, so they spread out instead of crowding into a lane together).

h, to go: a **distance field** over the screen and 24 rows above it, built when the screen moves: ticks from each tile
to the top, ignoring cars and logs (hops, ice slides by the game's `ice_slide_input`, sideways along a river free).
It's what solves ice puzzles and routes round walls. Tiles that can't reach the top count as reaching it with
`FIELD_STUCK_TICKS`, so it still points up as far as it can get. h is weighted by `h_weight_percent` (200): plain A*
tried every wait everywhere before committing to a long crossing (twenty lanes of road) and ran out of budget.

## Aggression and defence

Both are terms in the same search, off in core's defaults and set in `bots.ini`.

- **Kills.** When a hop on a path pushes someone, the search checks it with the rules: the victim (frozen where they
  are) is `PlayerState::push`ed and stepped on with `should_kill` until they've stood `kill_window_ticks` after
  landing (a car may be coming). A kill takes `kill_reward` off the path's score, once per path, and counts as a goal
  (it plans again after, everyone having moved); any other push costs `push_cost`.
- **Hunting.** Attack tiles are where a hop would push a player within `hunt_range_tiles` onto a road or river (a tile
  behind them, not a wall). A second field over the climb field's moves gives, from every tile, the ticks to the top
  by way of one (to the attack tile, the hop, the climb from the victim's tile), and h is the lesser of that, weighted,
  less the reward (unweighted, as the push takes off), and the plain climb. A big reward pulls the bot to a victim by
  the water; the fallback compares how far nodes have to go less the reward they've had, so a planned kill isn't
  passed over when the budget runs out.
- **Threats.** A threat map per search: tiles another player could push the bot from onto a road or river, from where
  they stand now (`threat_per_tick` a tick) or from one hop away (`threat_reach_per_tick`). A defensive bot waits for
  its log away from players behind it.

Tests: `aggressive_bot_pushes_someone_into_the_river` (straight behind an idle player on the bank, and hunting them
from two tiles over; a polite bot goes round), `defensive_bot_keeps_out_of_reach` (fewer ticks in reach of an idle
player behind it on the bank). `four_bots` reports whole games: polite, every death is falling behind; aggressive
and defensive, 8 of 9 deaths are pushes and rounds are half as long. With `bots.ini`'s first values the `bots` scene's
three bots push each other off the first bank within seconds.

The flies minigame has its own, much simpler bot (`core/src/bot/flies.rs`, `docs/flies.md`): a breadth-first search
over where it can stand and which way it faces, to where its tongue would reach the prize or a fly; fleeing when it
holds the prize. `BotSearch::think` hands over to it in the flies phases.

Still to come: modes (a bully picking victims, a coward retreating) as weight presets, and rewards for pushes that
put someone in danger without killing them outright.

## Playing like a person

`BotParams::default()` is the best bot (what core's tests check); the imperfections are all off there and set from
`windows/config/bots.ini` (`BotConfig`, `windows/src/bot_config.rs`, hot reloaded and copied into every bot each tick,
scores in ticks). Random draws come from the bot's own `FroggyRand` (map seed and player id) keyed by tick, so the
search and the game agree on them and runs are deterministic.

- `hop_gap`, `hazard_hop_gap`: ticks it waits after landing before hopping again, on safe ground and on a road or
  river. In the search (each node carries the first tick it may hop), so it slows the bot but never kills it. Waiting
  out a gap is one edge; hopping sooner (`hurry_cost` a tick of gap skipped) lets it run for a log that's about to
  leave, which strict gaps made impossible (a bot stuck on a bank for minutes). Nodes at a tile and tick are compared
  by score plus what hurrying out of their gap would cost (keeping each gap apart filled the budget with copies), and
  the out-of-budget fallback counts hurrying too.
- `fidget_chance`, `fidget_up`, `fidget_side`, `fidget_down`: in the countdown before a round, a hop now and then in a
  weighted random open direction (scene `bots_countdown`: round 1's countdown is skipped by `start_round`).
- `hesitate_chance`, `hesitate`: now and then on safe ground a much longer wait instead. Also in the search.
- `car_margin_tiles`: the search treats cars as this much wider each side (`Map::nearest_car_distance`), so it never
  cuts it finer.
- `mistake_chance`, `mistake_max_ticks`: a planned hop is pressed 1 to N ticks early (while waiting for it) or late
  (held), off the plan, which is dropped (it plans again once it lands). Outside the search, so it can kill: this is
  how bots get run over.
- `horizon_ticks`, `node_budget`: foresight. Short ones miss long routes across logs.

With the values first put in `bots.ini` (gaps 2-12 and 0-4, hesitating 10% of landings for 20-60 ticks, margin 0.3,
3% mistakes of up to 6 ticks), a lone bot climbs ~138 rows a minute instead of ~215 and died once in 30 minutes
(`survey_imperfect`).

## Cost

- **Replanning only when it matters.** A bot follows its plan until: it isn't where the plan expected (blocked,
  pushed), the plan has ended, another player's standing tile (or the one they're hopping to) changed within
  `REPLAN_NEAR_TILES` (or `hunt_range_tiles`, hunting) of the bot or the rest of its path, or the screen rose near the
  plan's lowest rows. `ThinkStats::replan` says which. (At first any change to a nearby player's state counted,
  including their hop's countdown, so a bot near others replanned nearly every tick.)
- **Waiting out a hop gap is one edge**, not a node a tick (which a long hesitation spent the budget on), and a plan
  being followed waits across it.
- **One search a tick between all bots** (`MAX_SEARCHES_PER_TICK`): another that wants one follows its stale plan, or
  stands at its plan's end, a tick longer; a bot not where it expected always searches.
- **A search's work is capped** by `tick_budget` (ticks stepped: edges, standing checks, kill checks) as well as
  `node_budget`, so its time is bounded whatever its nodes cost. A stepped tick costs ~0.1us optimised.
- **Core is optimised in dev builds** (`[profile.dev.package.crossy_multi_core]` in `windows/Cargo.toml`): searches
  were ~7x slower unoptimised. Results are identical either way (checked: every scene's states and captures). It
  doesn't slow the build: only core is optimised (not its dependencies or the client), rebuilding after a change to
  core took 5-6s against 8-12s unoptimised, and a client-only change doesn't rebuild core. Stepping through core in a
  debugger is worse (values optimised out): set `opt-level = 0` there while you do. Core's own `cargo test` (in
  `core/`) isn't affected.
- **Allocation**: thinking is meant not to allocate (a guide, not a rule): the node pool, heap, seen table
  (generation stamps), fields and plans are made once. `core/tests/bot_alloc.rs` allows a handful over ten seconds of
  two bots, to catch allocating per node or per search.

Numbers (`churn` report: three bots with `bots.ini`'s values and an idle player, release): 2-4 searches a second per
bot, ~0.1ms a tick on average, the worst search a few ms. In the debug client the F1 `Bots` block went from 3.5ms a
frame on average (12ms over the worst 60 frames) to 0.1ms (0.8ms).

## Checks

- `cargo test bot::` (core): a lone bot climbs 30 rows on the place scenes' seeds (road `r2`, ice `r3`, rivers `r8`,
  river `rt10`) without dying; each imperfection does what it says (gaps kept, hesitation on safe ground only, room
  left for cars, mistakes made and sometimes fatal).
- Reports, `cargo test --release <name> -- --ignored --nocapture`: `survey` (one bot, a minute each on 30 seeds: no
  deaths, ~215 rows a minute), `survey_imperfect` (the same with imperfections), `think_timing`, `four_bots` (whole
  games; the deaths are bots falling off the bottom behind the leader), `churn` (why and how often bots search, and
  what it costs), `tick_cost`, `field_cost`.
- Scenes: `bots` (three bots and an idle p1), `bots_race` (two bots race until round 2 starts far up the level: the
  camera bug the map's read check caught; slow, ~70s).

## Found on the way

- **Some ice sections couldn't be crossed** (7% of them): fixed on the branch `ice-fix`, see `docs/next-steps.md`.

## Next

- Bots in the lobby: board the raft (the field's goal the raft).
- Personalities (aggressive, defensive) and presets once the numbers are tuned.
- ~~A debug overlay of each bot's plan.~~ `set bot_debug` (`BotConfig::debug_view`).
- A bot sometimes falls well behind waiting on a log (`four_bots`, round 2): look at why.
