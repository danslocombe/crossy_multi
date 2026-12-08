# Bots: where they are

December 2026, on `main` (branch `bots`, merged). A short summary; `docs/bots.md` has the design and the details.

## Done

- **Groundwork in core.** The map has no lock: it's generated only by the `Timeline` between ticks, read through
  `&Map` everywhere else, and a read outside what's generated asserts (it caught a camera bug at round changes).
  `PlayerState::step` takes a `StepContext` instead of a whole `GameState`, so a bot steps itself at future ticks with
  the simulation's own rules (`step`, `should_kill`, `ice_slide_input`). States and captures stayed identical
  throughout.
- **A bot that plays a round** (`core/src/bot.rs`): weighted A* over its own moves at future ticks towards a distance
  field to the top of the screen (which is what solves ice puzzles), goals on safe ground, plans kept until something
  makes them stale. Alone it never dies in 30 minutes of seeds and climbs ~215 rows a minute.
- **Playing like a person** (all tunable): gaps after landing (shorter on roads and rivers, skippable at a cost to
  catch a log), hesitating, a margin round cars, mistakes (hops pressed early or late off the plan, which is how bots
  die), foresight; fidgeting in the countdown. Plans aim one hazard at a time (the safe row past the next road or
  river), which fixed bots stalling at river banks with gaps on.
- **Aggression and defence**: kills checked with the real rules and rewarded, hunting via an attack-tile field;
  a threat map that keeps it out of others' pushing reach. Polite by default (pushes cost), giving way to lower ids.
- **They look like bots**: an antenna (`antenna.rs`), a `GrassStalk` rooted on the head (one offset per skin in
  `bots.ini`) that wobbles as they hop and settles back up.
- **In the game**: `add_bot [count]` then `start_round`; tuning in `windows/config/bots.ini`, hot reloaded. Scenes
  `bots` and `bots_race`.
- **Cost**: core is compiled optimised in dev builds too (no slower to build), so debug and release bots cost the same. Bots replan only
  when it matters (someone moving near their path, the screen rising near their plan's bottom), at most one search a
  tick between them, and a search's work is capped (`tick_budget`). Three bots: ~0.1ms a frame on average; one search
  at most a few ms.
- **Tests**: headless crossings on fixed seeds, one per behaviour, an allocation guard; reports for surveys, whole
  games, timing and churn (`cargo test --release <name> -- --ignored --nocapture`).

## Next

1. **Tune `bots.ini`** (in progress): how passive, how aggressive, how often they blunder.
2. **The lobby**: bots board the raft (the field's goal the raft), so games start without `start_round`, and count
   towards the minimum players so one person can play.
3. **Difficulty presets** once the numbers feel right (per bot, `add_bot 2 hard`, or a lobby signpost).
4. **Modes**: a bully picking a victim, a coward retreating, switching with hysteresis; rewards for pushes that
   endanger without killing.
5. ~~**A debug overlay**~~ Done: `set bot_debug` draws each bot's plan and where it ends (green a goal, yellow the
   best it found in its budget, red no moves). With `bots.ini`'s imperfections most ends are yellow: searches run
   out of budget more than they reach a goal (`churn`: 44 goals, 242 fallbacks). Worth a look while tuning
   (`climb_rows`, `tick_budget`).
6. **The worst search** is still a few ms: a smaller `tick_budget`, cheaper ticks (cars are evaluated per tick per
   query), or spreading a search over frames.
7. **Map generation**: some ice sections couldn't be crossed; fixed (branch `ice-fix`, merged; it changed every
   seed's ice).
8. **Recording and tests with bots**: `.rtt` scenes rerun bots deterministically from `bots.ini`, so tuning changes
   them; a fixed parameter set for tests would decouple them.
