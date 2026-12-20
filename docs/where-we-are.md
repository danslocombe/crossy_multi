# Where we are (19 December 2026)

Notes to pick up from. Delete or fold into `docs/todo.md` once read.

## Branches

- **`main`** (pushed, `5e76e3d`): everything from the code audit and after. Stable.
- **`flies`** (pushed, branched from `main`): the flies minigame test. Not merged: play it first. `docs/flies.md` has
  the rules, numbers and what's not done.

## Done on `main` lately

- Player state: everything about a player is on `PlayerState` (`play: PlayState { Waiting, Playing, Out }`, `wins`);
  the rules hold only the game as a whole. `PlayerIdMap` is a fixed array.
- Audit fixes (`docs/code-audit.md`, status at the top): pushes check the tile they'll use, only `Playing` bodies
  block, countdown joiners wait for the next round, drawing from committed `play`, leaving isn't dying, no Lobby in
  a networked pause menu, offscreen margin checked, recordings line up across a pause, one SFX gain.
- Online leaving: a game goes on if enough players are left, else back to the lobby (countdown, round and cooldown
  all check); losing the coordinator falls back to a local lobby (no host migration, decided). The screen says
  WAITING FOR A PEER / PEER DISCONNECTED (`NetGame::screen_message`, `wobble_font.rs` with `spr_font_small`).
- Props (crowd, foliage) follow the committed state every tick (`PropScene`), so `goto` and the all-left screen are
  right.
- `docs/audit-followups.md`: what's left from the audit (mostly optional).

## Flies: next

Decided after the first look: movement stays exactly the race's; only the tongue changes. Rebuilt as: the tongue grows
standing still; reaching a wall yanks the toad to it, reaching a toad yanks them in front; one prize (the golden fly)
that trails its holder, taken by tongues, held at the end to win (overtime if loose); flies make the tongue longer
(the holder's is held short). 11x11 arena with four pillars. Flick and block modes are gone.

1. Play it (`cargo g`, in the lobby `flies 2`) and tune: reach, growth speed, yank speed, grace, whether the holder's
   tongue is held short (`windows/config/minigames.ini`, live; `docs/flies.md` table). Watch
   whether people ignore the prize till the end (then: total time held instead).
2. Road and river rows in the arena, with deaths as a setback (respawn, upgrades lost, prize dropped).
3. Art: flies, prize, tongue (placeholders drawn in `Client::draw_flies_world`).
4. Bots: they stand still in flies. Plan: `BotGoal { Climb, Flies }` chosen by phase, goals from the prize and flies,
   a tongue test in the search, replanning when things move.
5. Online: the `flies` command is local only (it sets the state). Starting it online needs it to be an input, then a
   rollback harness scenario (the harness already has a `flies` phase).
6. Small things seen: the countdown's "GO!" stays up a while after the start; a press in the countdown is buffered by
   the client and comes through as a hop just after go (fair start, but worth knowing).

## Other open things

- The missing logs when river rows are on screen (`ducks.md`): not looked at; needs a seed or a way to make it
  happen.
- Font: redraw `spr_font_small` (black outline, white fill, sized for the 160px screen).
- `web-server/Cargo.lock` (46 lines removed) left uncommitted on purpose. Untracked: `.claude/`, `ducks.md`,
  `windows/tests/scenes/pause_check.rtt` (your pause recording).
- `docs/todo.md`: re-record `recorded_3_0` (needs real play), the lobby river on the winner screen, drop `net_hops
  smooth/raw`.
