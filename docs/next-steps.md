# Next steps: towards a free full release

December 2026. Goal: tidy up, online play (rollback over Steam peer to peer), add some polish (a more engaging
lobby, one more biome), and release the full game for free, ideally in time for the Steam couch co-op festival in February.
`docs/progress.md` covers what's already done.

## Decisions so far

- **Screen movement**: a baseline upward scroll that starts after a short delay and gets progressively faster.
  Solves both stalled rounds (4.1) and flat difficulty (4.2).
- **Bots**: built on the `bots` branch (a search over the bot's own moves, not the old `GoUpAI`): they play
  rounds, can be made imperfect, aggressive or defensive, and are tuned in `bots.ini`. Next is the lobby (boarding
  the raft, a way to add them). `docs/bots-status.md`.
- **Unlocks on winning**: outfits (or hats) unlocked by winning games; worth trying. Biomes still to discuss.
- **Online play is full rollback** (decided December 2026), over Steam's peer to peer networking (NAT punching,
  relays when punching fails, invites through Steam lobbies). Remote Play Together still works as it always does
  (the game only runs on the host), but it isn't the plan for online. Where the work stands and what's next:
  `docs/online-status.md`.

## Online play (rollback): decisions needed

Where the work stands and where to pick up: `docs/online-status.md`.

Where it stands (December 2026): rollback sessions over the core (`rollback/`, `docs/rollback.md`) are soak tested
in `rollback_harness/`, machines can join and leave a session, and two game windows play a networked round over
localhost UDP (`--net`, `scripts\net_local.bat`). To decide, mostly by playing `net_local.bat` with `net_lag`
(each with what it costs):

1. ~~**Rollback, or Remote Play only?**~~ Decided: full rollback, over Steam peer to peer. No input lag for
   anyone, corrections when someone does something you didn't know about. Still worth playing at 30/60/100ms one
   way (`net_lag 30`, `60`, `100`) for decisions 2-5. The numbers to judge against are in `docs/rollback.md`
   ("What a player would see"): at 60ms another toad's hop is seen two thirds done; at 100ms a whole hop late and
   the game starts to stall; being pushed by someone you hadn't seen move happens as often as people push you.
2. **When to commit to UI.** Proposed rule, now in: movement is shown predicted (your own presses at once),
   outcomes only once committed: who's alive, round ends and the winner announcement, the game won, the next
   countdown come from the last frame with every input, about one one-way trip late (3 frames at 50ms). Shown as
   predicted (`net_outcomes predicted`), a toad in a car's path before we hear it hopped away dies and comes back,
   and with two players its round's winner announcement flashes up and goes: 2-3 times a minute at 45-80ms. Agree
   with the rule? Anything that should be shown at once anyway (your own death, say, which a push you didn't know
   about can undo)?
3. **How other players' late hops are drawn.** Now: constant length hops (`net_hops constant`, see
   `docs/rollback.md`): a late hop's first half skipped, its second half slowed so every hop is on screen for its
   length. The alternatives: `net_hops smooth` (a quicker hop from where they were; at 100ms+ a one-tick hop) and
   `net_hops raw` (as they are, jumping in partway). Does constant read well at 60-100ms?
4. **Input delay.** None by default: your own moves are instant, everyone else's arrive a one-way trip late. With
   `--net-input-delay 2` (in both windows) your own hops start 2 frames after the press and every correction is
   2 frames smaller (at 60ms: mean rollback 2.8 frames instead of about 4.8). Try 1-2, or rule it out.
5. **The prediction window and stalls.** 8 frames: past about 100ms one way the game stalls (freezes) waiting for
   inputs rather than predict further. A longer window means fewer stalls and bigger corrections.
6. **Disconnects.** The coordinator removes a peer it hasn't heard from in 3s (30s in `--net` windows, which you
   start by hand); everyone freezes meanwhile. Shorter? A "waiting for <player>..." message? And when the
   coordinator (the lobby owner) leaves the session ends for everyone: host migration, or not?
7. **Online lobby.** A networked game now starts straight into a round with one player per window and skins by
   player number. Joining from the lobby (the session supports machines joining mid-session) needs:
   - what a lobby drowning does online (today it removes the toad for good; "respawn instead of removal" in
     section 5 would fix it),
   - skins chosen in the lobby shared with everyone (they're client-only),
   - more than one player per machine (couch plus online; the session supports up to 8 a peer, 8 in all).
8. **Pausing online.** Now a window's pause menu leaves its toad standing in the game while the others play on.
   Or: anyone pausing pauses everyone?
9. ~~**Transport.**~~ Decided: Steam peer to peer (NAT punching, Steam's relays as the fallback, invites and peer
   ids through Steam lobbies); no server of our own. Localhost UDP stays for testing on one PC. The plan is in
   `docs/online-status.md`, "Next steps".
10. **The lobby river after a game** (`@FIXME` in `core/src/map/river.rs`, found by the harness, also in local
    play): the winner can hop onto the lobby river during the winner screen, where there's no raft. Block the hop,
    or drown them?

## 1. Loose ends (small, do first)

- ~~**Pick defaults** for the screen and the water.~~ Done (`c3b74ec`: Dan's look, variants dropped).
- ~~**Gamepads can't pause.**~~ Start on any raylib pad now pauses and unpauses (`input::toggle_pause`, on `bots`).
  Not yet tried on a real pad: check it, and that the pause menu's own Start/B handling doesn't fight it.
- **"Rebind Controllers" does nothing** now Steam Input is off (it calls `steam::trigger_controller_rebinding`
  only when `using_steam_input()`). Remove it, or replace it with a "controls" screen.
- **Integer scaling.** The 160x160 framebuffer is scaled to fit the window, so at e.g. 1080p (6.75x) game pixels
  come out uneven sizes. Snap to whole multiples with black bars (Steam Deck's 800px height is exactly 5x).
- **Separate the no-Steam dev build's output** (its own `--target-dir`, or an `.cargo/config.toml` alias) so a
  Steam build doesn't overwrite the exe the tests run. (Bit us again in December: a Steam build left the tests
  without a runnable exe.)
- ~~**Merge `multiplayer-replay-plan` into `main`**.~~ Done: it's an ancestor of `main`.
- **Decide on the replay prototype**: no longer a stash but the branch `multiplayer-replay-prototype` (`ccae424`).
  It predates the console and `main.rs` changes; the functional test harness now covers part of what it was for.
  Its headless core replay is still the right base for any future online multiplayer; keep the branch or drop it.
- **Some ice sections couldn't be crossed** (7%, `ice_audit` in `core/src/map/tests.rs`). Fixed (branch
  `ice-fix`, merged): generation checked each puzzle upside down (the block map's last row is the one
  it enters from, but it was placed at the top of the section), ignored the walls of the row below (and the row above
  could have wider ones), and let two sections stack (you'd slide from one into the next). Now none of 5738 sections
  over 1000 seeds can't be crossed, and `ice_sections_can_be_crossed` checks 30 seeds with the real step. Every
  seed's ice is laid out differently: `snow_walk` walks a different path (its marks still happen), `long_run` and
  `recorded_3_0` diverge late (tick 1797, tick 3016 of 3473). `recorded_3_0` has since stopped replaying at all
  (players join through core): re-recording it is in `docs/todo.md`.
- **Reflection phase 2** (optional): players on logs and the raft reflect under themselves (each sprite flipped
  about its feet, clipped to the water); leave shadows out of the reflection.
- **More recorded tests**: a log crossing, an ice section, pushes into traffic. Each is a few minutes of play with
  `--record`.

## 2. Remote Play Together

Remote Play Together streams the host's game; guests' input arrives on the host machine. Things to check:

| Check | Why |
|---|---|
| RPT is enabled for the full game's app id (3429480) in Steamworks | It's opt-in per app; the demo has its own app id (3459630). |
| Guest gamepads appear as raylib gamepads 0-3 | Steam presents guest controllers as virtual Xbox controllers. XInput allows 4 in total, and the host's own pads count, so 4 pads + 2 keyboard players is the cap. Test with 2-3 guests. |
| Guest keyboards | Steam can forward guest keyboards, but they all arrive as the host's keyboard, so two people on arrows control one toad. Probably "use a controller for Remote Play" in the store text, or leave as is. |
| Joining and leaving mid-game | Guests joining in the lobby, a guest disconnecting mid-round (pad vanishes: the player stays standing and dies to the screen; fine?), rejoining. |
| Pausing | Needs the Start-to-pause fix above; decide whether any player can pause. |
| Rumble | `XInputSetState` on the virtual pads: does it reach the guest? |
| Fullscreen / window | Borderless fullscreen and windowed both stream; check the CRT shader and integer scaling look right on the guest's end (it's a video stream, so scanlines and the RGB grille may shimmer: maybe recommend `classic`, or check `soft`). |
| Latency | Turn-by-turn hopping is forgiving; check the timing of car dodges feels fair for guests. |

Write the results up as a checklist; functional tests can't cover this, it needs two or three real machines.

## 3. Release checklist

- Build without the `demo` feature (`prepare_build.bat` currently passes `-F publish,demo,steam`): uses
  `GAME_APPID` and drops the "demo" title text. That's the only difference today.
- Store page: free, local + Remote Play Together multiplayer, full controller support, player count (2-6 local).
- Steam Deck: controller only, 1280x800 (integer 5x with the fix above), text legible at that size; the Linux
  build exists (`e55b768`), but Proton is the usual route.
- Achievements are optional; cheap ones would be "win a game", "win 3-0", "survive the ice", per biome.
- Credits / attributions screen (fonts: m3x6/m5x7, Roboto; music).

## 4. Design: what's clearly missing

From the code and the tests:

1. **Nothing forces a round to end.** The screen only follows the leading player (`update_screen_y`) and there's
   no timer, so if everyone waits, nobody dies and the round never ends. Two cautious players can stall
   forever. Crossy-road games solve this with pressure from behind: the screen starts creeping up on its own after
   a few seconds (getting faster), or a chaser (an eagle, a flood, a lawnmower) comes up from the bottom. A
   creeping screen is the smallest change: `RoundState` gets a creep timer in `core`, deterministic and testable
   (`screen_kill` already covers the kill). **This is the most important gameplay fix.**
2. **Difficulty is flat.** Map generation uses the same odds at every distance and every round (a quarter of rows
   start an obstacle section: about 15% of those are ice, the rest split evenly between roads and rivers); lane
   speeds are random per row but don't depend on progress. There's no arc to a round: row 200 is as hard as row 20. Ramping obstacle density and car
   speed with distance gives each round a natural end and builds tension. Biomes (below) are the natural way to
   express it.
3. **You can't play alone.** `minimum_players` is 2, so a single player can't start. Bots (on the `bots` branch)
   play rounds; what's missing is the lobby: bots boarding the raft and a way to add them, after which one person
   can start a game with bots. Also needed with bots: ending a round soon once every human is dead (or the creeping
   screen, 4.1), else people watch bots race for minutes.
4. **Nothing carries across games.** After `EndWinner` everything resets in the lobby. A session scoreboard (games
   won per player, shown in the lobby) gives a reason to play one more.
5. **Rounds-to-win is fixed at 3.** `GameConfig::required_win_count`; worth exposing in the lobby.

## 5. Lobby

Today: walk about, outfit switchers appear now and then, push each other, drown in the river (which removes you
until you press again), and board the raft to start. Ideas that use what's already there:

- **Diegetic settings.** Signposts or stepping-stones you hop onto to choose rounds-to-win (3 / 5), the biome
  deck (below), or "creep speed". The raft already works this way (stand on it to start).
- **A practice lane.** One road with traffic beside the lobby, to warm up and show new players what kills them.
- **The session scoreboard** as a trophy shelf or podium in the lobby; the last winner wears the crown.
- **Things to push.** Pushing is the game's one interaction between players; a ball to push into the river, or the
  hedgehog (`spr_hedgehog_strip5.png` is in the sprites but unused) wandering about.
- **Respawn instead of removal on drowning** in the lobby (keep the controller bound and pop back on the bank);
  removal is confusing for new players and for Remote Play guests.
- **Join prompts per free slot** ("press a button to join" bubbles) instead of the single keys hint.

## 6. Biomes

Today there's one mixed biome: grass paths with bushes, roads (1-5 lanes each way), rivers with logs (2-4
lanes), and ice sliding sections. A "biome" would be:

- row-type odds and lane-speed ranges (difficulty),
- a palette (`RowColorsConfig` becomes per biome) and row furniture (trees, blocks),
- optionally one signature hazard.

Candidates for the new one:

| Biome | Hazard | Notes |
|---|---|---|
| **Lava fields** | Lava rows with pushable blocks (push a block into the lava to make a path; Sokoban-ish) | Started on `origin/lava` (Dec 2024): `LavaRow`, `PushableBlock`. Pushing ties into the existing player push mechanic. Strongest fit. |
| Railway / town | Trains: rare, very fast, telegraphed by a warning light | Classic, easy to read, great with screenshake; a road variant in code. |
| Swamp | Lily pads that sink after a while | Variant of rivers; changes timing rather than layout. |
| Night | Darkness with light around each toad and headlights | Rendering-heavy; Crunda's lighting is the source. |

### Biomes and meta-progression

Biomes could be selected per round, or come in sequence by distance within a round (grass, then ice, then lava
as you get further, like zones). **Sequence by distance** gives each round the difficulty arc it's missing
(section 4.2) and makes reaching a new biome a moment, so it's worth doing whether or not anything is unlocked.

On permanent unlocks: in a party game the save lives on one machine, groups change (and Remote Play guests don't
carry anything), so gating content behind skill can mean a new group never sees it. A middle ground:

- Biomes appear by distance within rounds from the start, so everyone sees the next one when they get far
  enough. The lobby remembers the furthest biome ever reached and shows it (a map or signposts): the sense of
  discovery without locking anything.
- Once a biome has been reached, it can be picked as the starting biome from the lobby.
- Unlocks, if any, are cosmetic (hats, skins: there are 9 skins today) and come from playing (rounds played,
  biomes reached), not from winning.

## Screen movement: proposal

In `core` (simulation, so constants in code, not config):

- `RoundState` gains the round's elapsed time. After `delay` (~4s) the screen scrolls up at
  `speed = min(base + ramp * t, max)` rows per second (e.g. 0.3 rows/s rising to ~1.5 over a minute; a hop is
  1 row in ~0.13s, so it's always survivable by moving). Track the scrolled position in integer sub-row units so
  it stays deterministic.
- `screen_y = min(leader - 6, scroll_y)`, as now but with the scroll as a floor; the off-the-bottom kill rule is
  unchanged.
- Client: maybe a cue when the scroll starts (a sound, the bottom edge flashing).
- Tests: rounds now end without anyone moving, so `game_winner` (p1 stands still) changes, and the recorded
  3-0 game probably won't replay the same any more; re-record it. Add a test that an idle round ends.

## Bots

Built: `docs/bots.md` (design, tuning, costs) and `docs/bots-status.md` (what's done, what's next). Open questions
for the lobby: how players add and remove bots (a lobby spot, the pause menu, filling up a lone player's game), what
happens when every human is dead, and whether bots look different.

## Suggested order

1. Loose ends (section 1) and the creeping screen (4.1): small, and fix real problems.
2. A Remote Play Together session with the checklist (section 2).
3. Biome structure (odds, palette and furniture per biome, sequence by distance), then the lava biome from
   `origin/lava`. Add functional tests per biome hazard as it lands.
4. Lobby: settings signposts, scoreboard, respawn on drowning, practice lane.
5. Bots in the lobby (boarding the raft, adding them), then difficulty presets.
6. Release checklist (section 3).
