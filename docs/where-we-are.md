# Where we are (20 December 2026)

Notes to pick up from. Delete or fold into `docs/todo.md` once read.

## Branches

- **`main`** (pushed, `5e76e3d`): everything from the code audit and after. Stable.
- **`flies`** (pushed, branched from `main`): the flies minigame. Not merged. `docs/flies.md` is the full description:
  rules, every setting, how it fits, what's not done. Everything is committed: the tongue rebuild (`13a2e9e`), then
  bots, the HUD, the arena picture and decoration, the river, tongue timing and the reeling-in, the test arena.
  Left out on purpose: `web-server/Cargo.lock`, `.claude/`, `ducks.md`, `windows/tests/scenes/pause_check.rtt`.

## Flies: what it is now

Toads in a walled arena fight over the golden fly with their tongues; whoever holds it when the 30 seconds are up wins
(nobody: overtime, first to take it). Movement is exactly the race's; only the tongue is new.

- **Tongue**: stays in while standing still until it has a valid target within reach in its line (a fly, the prize, or
  a wall or standing toad two tiles off or more), then grows out at `step * n ^ exponent` up to reach (base, plus a
  tile per fly eaten, to a max) and can be cancelled by moving before it strikes. Its tip reaching a wall yanks the
  toad there; a standing toad gets yanked in front; the prize is taken; a fly is eaten. With `tongue_retract_at_max`
  it goes out once a stop (back in till they move). Going back in is instant in the game; the client draws it reeling
  in, a caught fly on its tip.
- **Prize**: trails its holder a tile behind; only another's tongue takes it (after a grace); loose, stepping on it
  takes it. A yellow arrow bobs over it from the countdown on; a glow on the bloom layer; a leash to its holder.
- **Flies**: wander, a few at a time; eaten by tongues or bodies; each is a tile more reach. Shadows under them.
- **Bots** (`core/src/bot/flies.rs`): breadth-first over (tile, facing) to where their tongue line reaches the prize or a
  fly; flee when holding. They don't yank on purpose.
- **HUD**: just the clock at the top (black, red and beeping in the last seconds). No scores (tongue length and the
  marker say it). The window crops about 6 pixels off the top and bottom, so keep things inside that.
- **Arena**: a picture, `ARENA_LAYOUT` in `core/src/map/arena.rs` (`#` wall, `.` floor, `o` pillar, `~` river row, `*`
  prize, `1`-`8` starts facing the prize). You've redrawn it (more pillars). Scenery round it: the race's stands a tile
  out from the side walls with crowds above and below, a little grass and foliage, bunting over the river's bank that
  the river (rows 17 down, no logs) reflects.

## Trying it

- In the lobby's console: `flies 1 3` (you on the arrows against three bots), `flies 2` (two local players).
- `arena <file>` plays a picture from a file without rebuilding (`arena` alone: back to `ARENA_LAYOUT`).
- Scenes: `flies` (a scripted take, yank and steal; plays the tests' arena), `flies_bots` (an idle p1 and three bots, a
  whole game; marks for the first catches, the first take and steal, the last seconds).
  `python windows/tests/functional/rt.py flies_bots` lists what happened.

## Where the settings are (all hot reloaded)

- `windows/config/minigames.ini` `[FliesConfig]`: the game (length, flies, reach, tongue timing, yanks, grace). A core
  config, read live by the simulation: local tuning only. Your tuned values are in there.
- `windows/config/ui.ini` `[FliesHudConfig]`: the clock, the prize marker, fly shadows, the tongue's reel-in speed.
- `windows/config/entities.ini` `[PropsConfig]`: arena foliage, the crowd round the stands, the bunting.
- `windows/config/effects.ini` `[GrassConfig] arena_patch_chance`; `windows/config/rendering.ini` `[BloomConfig]
  prize_glow_*`.

## Tests

- Core: `cargo test --release` in `core/` (flies, the layout, bots, and `core/tests/flies_tongue.rs` for tuned
  tongue timing in its own binary, since the config's global).
- Core's tests play the tests' arena, `core/tests/arenas/test.txt` (December's room), never `ARENA_LAYOUT`, so redraw
  freely.
- `windows/tests/functional/test_flies.py` plays the `flies` scene: on the tests' arena, but with `minigames.ini` as it
  is, so heavy retuning can still change how that scene plays out (it passes with your current values). Possible fix:
  test mode using core configs' defaults.

## Flies: next

1. Play it and tune. Watch for: everyone ignoring the prize till the end (then: total time held instead); yank speed;
   grace too short (the prize going back and forth); the clock maybe too big (`clock_scale` in `ui.ini`); the catch's
   dust hiding the reel-in.
2. Road and river rows in the arena with deaths as a setback (respawn, tongue upgrades lost, the prize dropped;
   yanking someone into traffic). Needs the arena picture to have road rows, and the rules to kill in flies.
3. Art: flies, the prize, tongues (all drawn in code: `Client::draw_flies_world`, `draw_fly`).
4. Bots: yank on purpose (grapple across, pull a hunter away); know when the prize's grace runs out.
5. Online: `flies` and `arena` are local only (they set the state and the map). Starting it online needs it to be an
   input, then a rollback harness scenario (the harness already has a `flies` phase).
6. Smaller: `bunting_y` is pixels, so it moves with the river only by hand; the countdown's "GO!" stays up a while;
   a press in the countdown comes through as a hop just after go.

## Done on `main` lately

- Player state: everything about a player is on `PlayerState` (`play: PlayState { Waiting, Playing, Out }`, `wins`);
  the rules hold only the game as a whole. `PlayerIdMap` is a fixed array.
- Audit fixes (`docs/code-audit.md`, status at the top). Online leaving: a game goes on if enough players are left,
  else back to the lobby; losing the coordinator falls back to a local lobby; WAITING FOR A PEER / PEER DISCONNECTED.
- Props (crowd, foliage) follow the committed state every tick (`PropScene`).
- `docs/audit-followups.md`: what's left from the audit (mostly optional).

## Other open things

- The missing logs when river rows are on screen (`ducks.md`): not looked at; needs a seed or a way to make it happen.
- Font: redraw `spr_font_small` (black outline, white fill, sized for the 160px screen).
- `docs/todo.md`: re-record `recorded_3_0` (needs real play), the lobby river on the winner screen, drop `net_hops
  smooth/raw`.
