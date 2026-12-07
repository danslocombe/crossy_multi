# Bots

December 2026. Bots are players driven by a search instead of a device: `core/src/bot.rs` (the search, in core so it's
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
- **Goal**: climbed `climb_rows` or reached `horizon_ticks`, standing on safe ground (not a road or river, so it plans
  whole crossings) where standing `safe_wait_ticks` more doesn't kill it. Out of budget (`node_budget`), it heads for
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

Personalities come later as weights on more terms, all in the same search (see the design discussion): a kill reward
and an attack-tile field for aggressive bots, a threat map for defensive ones, and a mode selector that picks weights.

## Playing like a person

`BotParams::default()` is the best bot (what core's tests check); the imperfections are all off there and set from
`windows/config/bots.ini` (`BotConfig`, `windows/src/bot_config.rs`, hot reloaded and copied into every bot each tick,
scores in ticks). Random draws come from the bot's own `FroggyRand` (map seed and player id) keyed by tick, so the
search and the game agree on them and runs are deterministic.

- `hop_gap`, `hazard_hop_gap`: ticks it waits after landing before hopping again, on safe ground and on a road or
  river (keep the second short: a long wait in every lane makes busy roads uncrossable, and the bot stalls before
  them). In the search (each node carries the first tick it may hop), so it slows the bot but never kills it.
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

Thinking is meant not to allocate (a guide, not a rule): once the `BotSearch` (shared, made with the first bot) and
each `Bot` exist, the node pool, heap, seen table (generation stamps), field and plan are fixed size.
`core/tests/bot_alloc.rs` counts allocations in `think` over ten seconds of two bots and allows a handful, to catch
allocating per node or per search (a debug build makes a couple, release none).

Release, one bot: about 30-40 searches a minute (the plan is followed in between), ~1ms each, worst ~4ms. Debug is
about five times that: three bots in the client average 3.5ms a frame (F1's `Bots` block).

## Checks

- `cargo test bot::` (core): a lone bot climbs 30 rows on the place scenes' seeds (road `r2`, ice `r3`, rivers `r8`,
  river `rt10`) without dying; each imperfection does what it says (gaps kept, hesitation on safe ground only, room
  left for cars, mistakes made and sometimes fatal).
- Reports, `cargo test --release <name> -- --ignored --nocapture`: `survey` (one bot, a minute each on 30 seeds: no
  deaths, ~215 rows a minute), `survey_imperfect` (the same with imperfections), `think_timing`, `four_bots` (whole
  games; the deaths are bots falling off the bottom behind the leader).
- Scenes: `bots` (three bots and an idle p1), `bots_race` (two bots race until round 2 starts far up the level: the
  camera bug the map's read check caught; slow, ~70s).

## Found on the way

- **Some ice sections can't be crossed.** Generation checks a section can be solved assuming you can enter it from
  below and leave it above at any column inside the ice's walls (x 5 to 14), but the path rows above and below have
  their own, often wider, walls. Seed `survey9`, round 1, rows -139 to -133: nothing reaches row -140 (checked with the
  real step). A round there stalls for everyone. The fix is in map generation (verify against the neighbouring rows),
  which changes seeds, so it needs its own change and re-recorded tests.

## Next

- Bots in the lobby: board the raft (the field's goal the raft).
- Personalities (aggressive, defensive) and presets once the numbers are tuned.
- A debug overlay of each bot's plan.
- A bot sometimes falls well behind waiting on a log (`four_bots`, round 2): look at why.
