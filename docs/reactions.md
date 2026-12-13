# Reactions: effects under rollback

Status: MVP on the `reactions` branch (built; see "The MVP" at the end). Background: `docs/rollback.md` ("In the game"), and the
discussion that led here (outcomes shown predicted flashed a winner announcement that a rollback took back).

## The problem

Client effects (sounds, dust, corpses, the winner announcement, shakes) fire by comparing this tick's state with
last tick's. In a networked game the state shown is a prediction that a rollback can rewrite, so an edge can be
missed, fire twice, or fire and turn out wrong. We don't want to think about rollback in every effect.

## The model

Every tick the client has two streams of frames:

- **view** (`Client::view`): the predicted present (`NetGame::predicted`, the session's newest frame). Current, but
  frames already shown can be rewritten. Across a round changeover (the predicted present in another round than
  committed) it's held at committed, so the scene only changes once that's committed.
- **committed** (`Client::committed`): the last frame with every input (`Session::committed_frame`). About one
  one-way trip behind; only moves forward; its frames never change (but for a peer being removed: the stronger
  **confirmed** frame, `docs/rollback.md`, is the one nothing can change).

In a local game they're the same: committed is the present. Code that reads the game for drawing or effects goes
through these two (and `Client::map`), never `client.timeline`, which is the local game (in a networked game a
mirror of the predicted present, for input and bots).

Client code is one of:

1. **Pose**: where things are and how they look, from one state, every drawn frame. Reads the view: players'
   positions and hops, the frame's cars and logs, the round's rows. Outcomes read committed's rules state: who's
   alive, the countdown and barrier, round and winner screens, crowns, the lobby (raft, ready zone), and the
   screen's scroll (`screen_y`, which the camera follows). A player is placed with the view's position and
   committed's rules (`to_public`).
2. **Reactions**: things that happen because something changed. A reaction is given consecutive simulation frames
   `(prev, next)` and diffs them, like the old code diffed ticks. It reads positions and randomness from that pair
   (not from entity counters), so every peer reacts the same way.
3. **Continuous systems** (water, grass, snow, wear, road air): they integrate positions every tick. For now they
   keep reading the view (MVP leaves them alone).

## The driver

One place feeds reactions (`windows/src/reactions.rs`), each tick after the simulation:

- **committed pass**: for every frame f newly committed, in order, run every reaction on `(state f-1, state f)`.
  Each pair exactly once, never withdrawn. In a local game: one pair a tick, as before.
- **speculative pass**: reactions marked speculative also run on the predicted frames past committed. Each firing is
  recorded by key `(kind, subject, frame)`; a key already fired doesn't fire again (a frame replayed after a
  rollback, or the same event seen again when its frame becomes committed), and within a small tolerance of frames
  (an event a rollback moved by a frame or two is the same event). Keys for committed frames are forgotten once
  the committed pass has seen them. A speculative reaction that turns out wrong is left to finish (MVP: only short
  sounds and dust are speculative).

`crossy_rollback::reactions` has the bookkeeping (`ReactionCursor`, `FiredKeys`), no raylib, unit tested; the
harness runs the cursor per peer and checks every peer's committed reactions see exactly the reference run's
events, once each, in order.

## Policies (MVP)

| Reaction | Pass | |
|---|---|---|
| Hop start: hop sound, push sound, rumble, dust | speculative for this window's own players, committed for others | your own hops at once; others' when committed (they're seen late in the view anyway) |
| Death: corpse or drowning bubbles, sound, shake, whiteout, rumble | committed | a push you didn't know about can save you |
| Round end: winner face and text, no winner | committed | |
| Round start (into the countdown or the lobby): last round's dead drawn again (`created_corpse` cleared) | committed | paired with the death reaction that set it |

Round changeover: while the predicted present and committed are in different rounds, the view is committed, so
everything is drawn from it (no scene change until it's committed; nobody's input matters across the boundary).

## Later (not in the MVP)

- Countdown numbers, "go", lobby and round transitions (whiteout, noise, music), joins, crowns, outfit switching:
  reactions on the committed pass (some still diff ticks of committed's rules state: `StateTransition`).
- Late speculative reactions: skip ahead, or skip when too late.
- Withdrawing a speculative reaction that turned out wrong.
- Continuous systems on the committed pass (identical on every peer, about one trip late) or the view, per system.
- Where events come from: diffs now; core-emitted per-frame events if a diff can't recover something cleanly.

## The MVP (built)

- `crossy_rollback::reactions`: `ReactionCursor` (each committed frame once, in order) and `FiredKeys` (fire once by
  key, a 2 frame tolerance, forgotten once committed). Unit tests in `rollback/src/reactions/tests.rs`.
- `windows/src/reactions.rs`: the driver (`react`, called in `Client::tick` after the players' pose, before the
  round-start resets) and four reactions, an enum (`Reaction`) run in the order of `COMMITTED_REACTIONS`, with
  `SPECULATIVE_REACTIONS` also run on predicted frames: hops (`react_to_hops`), deaths (`react_to_deaths`), the
  round's end (`react_to_round_end`, which calls `BigTextController::announce_round_end`), and the round's start
  (`react_to_round_start`, which clears the `created_corpse` deaths set; `PlayerLocal::reset` no longer does).
  Their code came out of `PlayerLocal::tick` and `BigTextController::tick`; `kill_animation` takes the frame's state
  and map, and keys its randomness by the frame. The "no winner" text when the survivor dies in the cooldown stays in `BigTextController`
  (it shows while the cooldown's state says so).
- `Client::view` and `Client::committed` (`NetGame::view`, `NetGame::committed`): every read of the game for
  drawing and effects says which it wants; the view is held at committed while the predicted present is in another
  round. (Before, `NetGame::show` wrote a composite into the client's timeline: predicted positions with committed's
  rules state, read through `timeline.top_state()` without saying which was which.)
- Checks:
  - Local game: game state identical (every scene's per-tick JSON), the functional tests pass (they count
    corpses every tick, so deaths react on the same tick). Captures change only by the hop dust (4 to 45 pixels
    near hops: its randomness and position now come from the frame pair).
  - Two windows of bots at 50ms, 60s: every hop of a window's own player fired from the speculative pass and
    none from the committed one, every hop of the other's from the committed pass (the same count the other window
    fired for itself), no duplicates, no undone round ends, no desyncs.
  - Harness (`check_reactions` in `rollback_harness/src/run.rs`): every peer's committed pass sees exactly the
    reference run's hops, deaths and round ends, once each, in order, in every run where nobody leaves. Driven
    by the predicted present instead of committed it fails at once (a remote hop predicted away is never seen starting).
    Soaks: 400 runs, none failed.
