# Reactions: effects under rollback

Status: built on the `reactions` branch, effects driven by core's events (see "What's built" at the end).
Background: `docs/rollback.md` ("In the game"), and the discussion that led here (outcomes shown predicted flashed a
winner announcement that a rollback took back).

## The problem

Client effects (sounds, dust, corpses, the winner announcement, shakes) used to fire by comparing this tick's state
with last tick's. In a networked game the state shown is a prediction that a rollback can rewrite, so an edge can
be missed, fire twice, or fire and turn out wrong. And comparing states loses what happened between them: a hop
straight after landing (moving to moving), why a player died, being pushed versus hopping. We don't want to think
about rollback in every effect, or shape the game state so a comparison can recover things.

## The model

**Core emits events; it knows nothing about networking.** `Sim::tick` writes what happened in the tick
(`crossy_multi_core::events::Event`: `Hop`, `Slide`, `Pushed`, `Death { cause }`, `Joined`, `Left`, `SkinChanged`,
`RoundCountdown`, `Countdown`, `RoundStarted`, `RoundEnded { winner }`, `RoundWon`, `GameWon`, `BackToLobby`) into
`Sim::events`, next to the new state. The rules for core:

1. Emit an event where the thing happens (`events.push(Event::Death { .. })` where the player is killed). The
   lowest-level functions return what happened as values (`PlayerState::step` returns its `Push` and
   `MoveStart`, `kill_cause` its `DeathCause`), and `GameState::simulate_events` collects them, so the bot search,
   which calls those functions thousands of times, pays nothing.
2. Events are write-only: the simulation never reads them, so they can't change determinism.
3. They aren't part of `GameState`: never checksummed, never rolled back. A replayed tick makes its events again.
4. Core never decides how an event is shown. That's the client's policy.

`Timeline` (rollback) keeps each frame's events alongside its inputs (`events_at`); a replay overwrites them. So
every frame's events exist in two versions over time: **predicted** (can still change) and **committed** (final,
but for a peer being removed).

Every tick the client reads the game as:

- **view** (`Client::view`): the predicted present (`NetGame::predicted`, the session's newest frame). Current, but
  frames already shown can be rewritten. Across a round changeover (the predicted present in another round than
  committed) it's held at committed, so the scene only changes once that's committed.
- **committed** (`Client::committed`): the last frame with every input (`Session::committed_frame`). About one
  one-way trip behind; only moves forward; its frames never change (but for a peer being removed: the stronger
  **confirmed** frame, `docs/rollback.md`, is the one nothing can change).
- **events** (`Client::events_at`, `Session::events_at`): each frame's events, as above.

In a local game they're all the present. Code that reads the game for drawing or effects goes through these (and
`Client::map`), never `client.timeline`, which is the local game (in a networked game a mirror of the predicted
present, for input and bots).

Client code is one of:

1. **Pose**: where things are and how they look, from one state, every drawn frame. Reads the view: players'
   positions and hops, the frame's cars and logs, the round's rows. Outcomes read committed's rules state: who's
   alive, the countdown and barrier, round and winner screens, crowns, the lobby (raft, ready zone), and the
   screen's scroll (`screen_y`, which the camera follows). A player is placed with the view's position and
   committed's rules (`to_public`). Whether a player is drawn is committed's `PlayerState::play`
   (`PlayerLocal::is_drawn`: only `Playing`), never a flag a reaction set: a window that joins from a snapshot,
   or comes back from its menu after the history it could react to, draws what's there.
2. **Reactions**: things that happen because something happened in the game: one per event, given the event and
   its frame (the states before and after it). They read positions and randomness from those (not from entity
   counters), so every peer reacts the same way.
3. **Continuous systems** (water, grass, snow, wear, road air): they integrate positions every tick. For now they
   keep reading the view.

## The driver

One place feeds reactions (`windows/src/reactions.rs`, `react`), each tick after the simulation. Each kind of event
has a **policy** (`policy`), how patient its effects are:

- **Committed**: fire when its frame is committed. Never wrong (but for a peer being removed).
- **Speculative**: fire as soon as it's predicted, once, by key `(kind, subject, frame)`, with a tolerance of a
  couple of frames (an event a rollback moved by a frame or two is the same event).

Two passes:

- **committed pass**: each newly committed frame's events, once, in order. Committed-policy events fire;
  speculative ones fire unless their key already fired (they arrived with a late input and were never predicted,
  or this is a local game, where everything is committed at once).
- **speculative pass** (networked games): the events of the predicted frames past committed whose policy is
  speculative, each by key, so a frame replayed after a rollback, or the same event seen again when its frame
  becomes committed, doesn't fire it again. Skipped for frames in another round than committed (the view is held
  there). Keys are forgotten once the committed pass has seen their frame. A speculative reaction that turns out
  wrong is left to finish (only short sounds and dust are speculative so far).

A window whose menu is open (networked games go on meanwhile) doesn't react: `reactions::skip` moves the cursor to
committed each tick, so it doesn't play a burst of old sounds when it's back. What lasts is drawn from the state.

`crossy_rollback::reactions` has the bookkeeping (`ReactionCursor`, `FiredKeys`), no raylib, unit tested. The
harness runs the cursor per peer and checks every peer's committed events are exactly the reference run's, once
each, in order.

## Policies

| Event | Effects | Policy | |
|---|---|---|---|
| `Hop` | hop sound, dust where they set off; if it pushes, the push sound and rumble | speculative for this window's own player, committed for others | your own hops at once; others' are seen late in the view anyway |
| `Pushed` | the pushed player's hop sound, dust and rumble | as `Hop`, by the pushed player | |
| `Death` | by its cause: drowning bubbles (river, carried off) or a corpse (car; fallen off the bottom: whichever the row was), sound, shake, whiteout, rumble | committed | a push you didn't know about can save you. A toad drowned in the lobby is gone from the frame's state: where they were going in the frame before. Players gone are removed after the reactions (`Client::tick`), and removing one plays nothing (leaving isn't dying) |
| `RoundEnded` | the winner's face and text, or no winner | committed | |
| `RoundCountdown` | noise; from the lobby (round 1) the intro sound, a flash, shake and the car sound; players reset (crowns shown afresh) | committed | |
| `Countdown` | 3, 2, 1 (and its sound) | committed | |
| `RoundStarted` | "go" | committed | |
| `GameWon` | the champion text, and the pinwheel behind the winner | committed | |
| `BackToLobby` | noise, a flash and shake; players reset | committed | |
| `Joined` | the join sound, flash, shake, rumble; in the lobby their greeting | committed | a new player is drawn once their join is committed |
| `SkinChanged` | their greeting in the new skin, shake, flash, sound (the entity's skin follows the committed state) | committed | |
| `Slide`, `Left`, `RoundWon` | nothing yet | committed | |

Round changeover: while the predicted present and committed are in different rounds, the view is committed, so
everything is drawn from it (no scene change until it's committed; nobody's input matters across the boundary).

A new kind of thing (pushable blocks, lava, a minigame's entities) is an event in core where it happens and a line
in `policy`; its effects go in `react_to_event`.

## Later

- No effect compares states any more. The props (foliage, the stands and the crowd) follow the committed state
  every tick (`PropScene`: made afresh when it's in another round or lobby than they were made for), so a
  fast-forward (`goto`, `start_round`) or a window joining late gets them too. The only thing still comparing
  committed rules states tick to tick (`StateTransition`) is the camera snapping to a new round's start.
- Late speculative reactions: skip when too late (a remote player's hop is predicted only once their input
  arrives, a few frames in the past).
- Withdrawing a speculative reaction that turned out wrong: the committed pass can see which fired keys never
  became committed events.
- Continuous systems on the committed pass (identical on every peer, about one trip late) or the view, per system.
- Joins and leaves as events (they're inputs; the functional tests' JSON still diffs controllers for them).

## What's built

- `crossy_multi_core::events` (`core/src/events.rs`): `Event`, `DeathCause`. `GameState::simulate_events`,
  `Sim::events`; `PlayerState::step` returns a `MoveStart`; `crossy_ruleset::kill_cause` (`should_kill` is
  `kill_cause(..).is_some()`). Tests in `core/src/sim/tests.rs`: a hop on the landing tick, a push, a lobby drowning.
- `Timeline::events_at`, `Session::events_at`; `Timeline::show_state` keeps nothing before the shown state. Tests in
  `rollback/src/timeline/tests.rs`: a frame's events after corrections are the reference run's.
- `crossy_rollback::reactions`: `ReactionCursor` (each committed frame once, in order) and `FiredKeys` (fire once by
  key, a 2 frame tolerance, forgotten once committed). Unit tests in `rollback/src/reactions/tests.rs`.
- `windows/src/reactions.rs`: the driver (`react`, called in `Client::tick` after the players' pose), `policy`,
  `react_to_event`. `kill_animation` takes the frame's state and map, and keys its randomness by the frame. The
  "no winner" text when the survivor dies in the cooldown stays in `BigTextController` (it shows while the
  cooldown's state says so).
- `Client::view`, `Client::committed`, `Client::events_at` (`NetGame::view`, `NetGame::committed`): every read of
  the game for drawing and effects says which it wants.
- Functional tests' JSON: hops, slides, pushes, deaths (with core's cause), rounds and games won come from core's
  events of each committed frame (`functional_test::event_json`); the state, title, joins, leaves and skins from
  snapshots of the client.
- Harness (`check_reactions` in `rollback_harness/src/run.rs`): every peer's committed pass sees exactly the
  reference run's events (all kinds), once each, in order, in every run where nobody leaves. Driven by the
  predicted present instead of committed it fails at once.
- Checks when moving to events: every scene's per-tick states identical; captures identical (366 frames over 14
  scenes; sounds aren't captured); the JSON's events changed only where comparing states had been wrong: a pushed
  player no longer also gets a `hop`, the game's last `round_won` (missing before: `EndWinner` has no win counts),
  `slide` events (new), and a lobby drowning is a river `death` (before, only a `leave`). Soaks: 350 runs, none
  failed. Two windows at 60ms with jitter and loss through four rounds: no desyncs.
