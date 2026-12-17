# Road Toads code audit

17 December 2026 | `main` at `740db3f`

**Status:** 1, 2, 3, 5 and 6 fixed (with the player state refactor: `docs/players-plan.md`, steps 6 and 7). 4: a
networked game's pause menu has no Lobby and the local restart refuses online (leaving a session is an online
decision, step 9). Smaller issues: the offscreen margin is checked (`config::check_values`); the tick count
stands still while paused, so recordings line up (needs checking by hand: it needs a real keyboard). Open: the two
SFX volumes (a decision: which gain is right).

Measured (the design note on drawing; release build, one tick per frame, `--perf-log`): `long_climb` frames 6.9ms
mean, 10.3ms worst; six invincible bots in a round (survey0) 7.5ms mean, 9.5ms worst: within the 16.7ms budget.
`DrawEntities` is about 0.2ms (0.3ms worst), so the depth list and lookups by id aren't worth changing.
`ReflectionPrepass` is the biggest block (3.8 to 4.3ms mean, 6.3ms worst), and almost all of it is flushing its
batch to the GPU at the end (about 3ms; drawing the background, grass and entities into it is about 0.8ms): what
it draws costs the GPU (or the driver), not the sort. Worth a look if frames get tight.

**Fix push resolution and countdown joins first.** All three gameplay bugs below reproduced in the
non-Steam client. They can change who wins even when every peer agrees on every frame. Before exposing
online play to players, also fix what happens when a window leaves for the lobby or misses events.
None of this needs a new framework.

I reviewed the active Rust simulation, rollback session and harness, and the Windows client's input,
reactions, drawing, configuration and recording paths against `AGENTS.md`, `docs/brainstorm.md`,
`docs/reactions.md` and `docs/rollback.md`. This was a targeted review, not a line-by-line review of
every effect, a Steam playtest or a frame-time benchmark. The retired web projects were out of scope.

## Reproduced in the game

Each example is a temporary `.rtt` scene. Save it as `tmp\audit.rtt` and run from the repo root:

```powershell
cargo build --manifest-path windows\Cargo.toml --no-default-features
windows\target\debug\roadtoads.exe --test tmp\audit.rtt --json tmp\audit.json
```

### 1. High: a sideways push can put two live players on the same tile

```text
seed rt15
ticks 65
controllers 3
start round
p1 9w24d
p2 9w
p3 29w
```

At tick 35, P1 pushes P3 right while P3 is more than halfway through a hop from `(10,16)` to
`(10,15)`. The game checks whether `(11,16)` is free but pushes P3 to `(11,15)`, where P2 is standing.
At ticks 45 and 65, **P2 and P3 are both alive and stationary at `(11,15)`**. This isn't a drawing glitch.

`StepContext::can_push` checks from `player.pos` (`core/src/player.rs:150-159`), but `PlayerState::push`
uses the hop target after halfway (`:252-274`). The move loop assumes only one player can occupy a spot
(`:290-309`). Compute the destination once, check that tile, and apply that same destination. Test
both sides of halfway with the old and new destinations alternately occupied.

### 2. High: an invisible player waiting for the next round can block a push

```text
seed lobby1
ticks 840
controllers 3
start lobby
p1 9s8s8s8s8s8s705d8w8w8w8w8w8w8w
p2 39s8s8s8s8s8s8s655w8w8w8w8w8w8w
p3 745d
```

Run again with just `p3` on the last line. In both runs P1 is at `(10,10)` and P2 at `(10,9)` on
tick 823. Without P3, P1 pushes P2 to `(10,8)` on tick 824. With P3, **neither player moves**.
P3 joined after the start and is `NotInGame` at `(10,8)`, invisible but occupying the push destination.

Ordinary moves skip inactive players (`core/src/player.rs:283-288`). The push check counts everyone's
position and moving target, including dead players (`:130-159`). Apply the same `Alive` rule there.
Keep the paired replay as a regression test and cover a dead player with a pending move too. Bot
planning also calls this helper (`core/src/bot.rs:736`).

### 3. High: joining during the countdown bypasses the starting line

Use `windows/tests/scenes/lobby_raft_start.rtt`, change `controllers 2` to `controllers 3`, and append
`p3 499d`. On tick 744 P3 is `NotInGame` at `(10,10)`. On tick 745 P3 becomes `Alive` **six rows ahead**
of P1 and P2 at y=16, already beyond the barrier at y=12.

Joins get a lobby spawn even during warmup (`core/src/game.rs:447-475`). Warmup remembers who's in
the race, but at "go" the rules replace that list with every registered player
(`core/src/crossy_ruleset.rs:64-67,284-290`). Carry the eligible players forward as intended, leaving
newcomers out until the next lineup. Check that a join on the final countdown tick waits too, and
that the next round puts them on the line. If late entry is desired instead, place them on the line
before making them active.

## Before online release

These are code traces, not live multiplayer reproductions. They concern the window's view and controls,
not evidence that peers compute different simulation states.

### 4. High: Pause > Lobby replaces the local map but keeps the online session

The menu offers Lobby unconditionally (`windows/src/pause.rs:103-107,181-186`). It calls the local
restart path, which picks a new seed, clears the entities and resets the input controller to peer 0.
The still-attached session immediately mirrors its old state back (`windows/src/client.rs:293-298,357-412`).
Mirroring copies the state, **not the seed** (`rollback/src/timeline.rs:179-183`, `core/src/sim.rs:33-37`).

The window can draw different terrain from the simulation and lose its control bindings. A player on
a log can hit the panic when the replacement map has no river there (`core/src/map/mod.rs:333-345`).
Hide the local restart online until there's an explicit leave operation. Then detach the session before
rebuilding local state. Check both host and guest, including leaving while on a log.

### 5. High: visibility depends on having witnessed the death or reset

A late join starts from a snapshot, not the events that led to it (`rollback/src/session.rs:435-483`).
Likewise, a paused window advances the session but returns before processing reactions
(`windows/src/client.rs:385-412,516`). Only 72 frames of history are kept by default
(`rollback/src/session.rs:59-71`); the reaction cursor skips missing frames (`windows/src/reactions.rs:165-203`).

`PlayerLocal::is_drawn` excludes `NotInGame` but accepts `Dead` if `created_corpse` is false
(`windows/src/player_local.rs:495-496,525,544-549`). The flag is set by a death reaction and cleared by
a reset reaction (`windows/src/reactions.rs:318-329,359-363`). A late joiner can therefore see a dead
toad as alive, or a returning window can keep a respawned toad hidden.

Derive visibility from committed `AliveState`; keep sounds and particles as one-shot reactions.
On joining or resuming, reconcile persistent visuals from the current state and skip stale effects.
Test joining after a death with two survivors, then pausing across a round reset for longer than the
history window. Assert what is drawn, not just the session checksum.

### 6. Medium: a disconnect plays a death effect even when nobody died

Core distinguishes a leave from a drowning (`core/src/game.rs:425-434`, `core/src/crossy_ruleset.rs:204-209`).
The client calls `kill_animation` whenever a player disappears from both states, before it processes
the events (`windows/src/client.rs:503-516`). That chooses a car hit or drowning from the last drawn
position and plays sound, shake and flash (`windows/src/player_local.rs:731-778`). The death reaction
itself ignores the supplied cause and skips players already removed (`windows/src/reactions.rs:236,318-329`).

Make removal just remove the entity. Use `Death` and its cause for the effect, with the event frame's
position or the previous state for a lobby drowning. Check a departure on land produces no corpse
and a lobby drowning still produces one splash.

## Smaller issues worth fixing

| Priority | Code trace | Recommendation |
| --- | --- | --- |
| Medium | **Pausing breaks local recordings.** The outer tick advances while the local simulation is paused. The recorder saves those gaps as idle time, not pauses. Playback advances traffic through them (`windows/src/main.rs:390-394,431-448,572-574`, `windows/src/scripted_input.rs:117-137`, `windows/src/functional_test.rs:901-927`). | Count only unpaused gameplay ticks in the recording or record pause transitions. Compare a car crossing before and after replaying a pause. |
| Medium | **The same SFX setting has two volumes.** Loading applies `base * volume`; moving the slider applies `base * volume * 0.5` (`windows/src/audio.rs:55,70-74`, `windows/src/pause.rs:242-252`). | Use one gain calculation. Moving down and back up should sound the same as restarting. |
| Low | **An invalid offscreen margin can panic while drawing.** `margin = 81` parses, but the first offscreen bubble calls `clamp(81, 79)` on a 160-pixel screen (`windows/src/config_manager.rs:647-652`, `windows/src/offscreen.rs:34,59-61`). | Validate a finite margin in `0..=80` on config apply, log the error and keep the previous valid value. |

## Design principles: what to keep and what to watch

- **Keep the simulation and rollback split.** Core owns outcomes, the client owns presentation, and
  `Sim` generates the map between ticks. The reference run uses the same `Sim`
  (`rollback_harness/src/run.rs:701-711`), so matching checksums prove agreement, not fair rules.
  The existing core, rollback and six functional round tests passed alongside the three reproductions.
  Add the gameplay invariants above to the existing suites rather than relying on more soak runs.
- **Keep drawing read-only.** The main and reflection passes share `IsEntity::draw(&self)`, and the
  client advances entity visuals separately (`windows/src/entities.rs:308-319`, `windows/src/client.rs:660-665`).
  The visibility bug is about which state to read, not a reason to advance animations in draw.
- **Measure before optimizing.** Both passes build and sort a depth list, then each draw scans its
  entity type by ID (`windows/src/client.rs:821-831,1133-1168`, `windows/src/entities.rs:367-375,507-521`).
  A group of n entities can cost quadratic lookup work. Profile `DrawEntities` and `ReflectionPrepass`
  on a crowded scene against the 16.7 ms budget. If significant, sort type/index pairs valid for that
  draw instead. There is no measured frame-rate regression here.
- **Treat style drift as maintenance, not a release blocker.** Existing inline tests in
  `core/src/game.rs:503`, `core/src/map/icy.rs:556` and `core/src/bitmap.rs:49`, closure chains in
  `core/src/crossy_ruleset.rs:315-345`, and string lookups in `windows/src/sprites.rs:225-254` predate
  or diverge from the preferred patterns. Use sibling test files and explicit loops for the fixes.
  Don't rewrite working systems just to remove closures or replace the project's global config pattern.
