# Client lifetimes: game, scene and presentation

Status: implemented on the `client-lifetimes` branch (after merging `flies` into `main`), not yet merged back
into `main`.

## The problem

The native client links `core` directly, but it still carries two things from the old web/JS client:

- serialization-shaped view DTOs (`PlayerStatePublic`/`to_public`, `ObstaclePublic`) that flatten core state for
  rendering even though nothing on the PC serializes them;
- visual caches that outlive the thing they were built for, keyed by weak identities (`round_id`,
  `PropScene::Arena`). `goto`/restart can create a new game with the same seed, game id or round id, and the caches
  keep stale props, water, grass, snow, etc.

`Client` also has two live-game representations in a networked game: the session's timeline and the client's
`timeline` mirror, kept in sync by `NetGame::mirror`. Local and networked readers branch on `net.is_some()` instead
of using one game interface.

## Lifetimes

Everything client-side belongs to one of three lifetimes:

1. **App** — GPU resources (shaders, render targets, textures, sprite/font handles; but for road air's field
   textures, see below), settings, audio/music, title screen, pause, console, recording/capture buffers, frame ring
   buffer, global animation clock, `VisualEffects` (a flash or shake runs on over whatever's replaced under it).
2. **Session/game** — one installed game: the `Game` source, input bindings/bots, reaction cursor/fired keys,
   camera and transition state (`prev_rules`). Survives rounds; replaced only when a new game is installed (`goto`,
   `new`, going online, returning to a local lobby after losing a net session), always by `Client::install_session`,
   which tells a networked game's other machines that this one's gone. Hosting (`Client::promote_to_net_host`) isn't a
   new game: the session's `Game` goes from `Local` to `Online` where it is, and the rest stays.
   `BigTextController` (in `UiState`) and the title's actors (`actor_controller`) aren't in `SessionState`, but
   `install_session` makes them afresh too.
3. **Scene/round** — one `SceneKey`: props/crowd/foliage entities, cars and logs entities, bubbles/corpses/dust/
   snowflakes/outfit switchers, player visual entities, water/river-life/grass/wear/snow/road-air per-scene state,
   any other world-only decoration. Replaced whenever `SceneKey` changes.

Container recreation is the reset mechanism. A new session gets a new session state; a new scene gets a new
`SceneWorld`. Nothing has to remember to reset individual objects. Persistent things are siblings, not fields inside
the recreated containers.

```rust
struct Client {
    gfx: GfxResources,
    ui: UiState,             // big text, visual effects
    session: SessionState,   // Game, input controller, reactions, camera, prev_rules
    scene: SceneState,       // key + SceneWorld
    ...
}

struct SceneState {
    key: SceneKey,
    world: SceneWorld,
}
```

`SceneWorld` owns only scene-lifetime data. `BigTextController`, `VisualEffects`, `Reactions`,
`PlayerInputController`, `Camera` and `prev_rules` are session/UI state and stay outside it. In particular:

- champion text (`GameWon`) and countdown text (`RoundCountdown`) are created on `SceneKey`-changing frames;
- whiteout/screenshake are triggered by transitions and must survive the scene swap;
- reactions must keep their cursor/fired keys across transitions and process the transition frame's events once;
- input device/bot bindings survive rounds and lobby/scene changes.

`SceneWorld` is drawn through long-lived renderer resources (`GfxResources`: `Water`, `Snow`, `RoadAir`...), so
recreating a `SceneWorld` doesn't recreate shaders or render targets. The exception is road air: each road's `AirBlock`
owns its two field textures, as they're sized by the road. They're made when the road comes on screen and unloaded
when the block's dropped, with its road or with the scene.

## SceneKey

Core owns the scene identity:

```rust
pub struct SceneKey {
    pub game_id: u32,
    pub round_id: u8, // 0 lobby/end screens, 255 flies arena, otherwise race round
}

impl RulesState {
    pub fn scene_key(&self) -> SceneKey { ... }
}
```

Recreate the scene when `committed().rules_state.scene_key()` changes:

- Lobby → RoundWarmup: `(G, 0) → (G+1, 1)` — recreate
- RoundWarmup → Round: same key — keep
- Round → RoundCooldown: same key — keep
- RoundCooldown → next RoundWarmup: `(G, n) → (G, n+1)` — recreate
- RoundCooldown → EndWinner/AllLeft: `(G, n) → (G, 0)` — recreate
- EndWinner/AllLeft → Lobby: same key `(G, 0)` — keep lobby scenery
- Lobby → FliesWarmup → Flies → FliesEnd: `(G, 0) → (G, 255)` — recreate on entry, keep the arena through the
  countdown/game/results
- FliesEnd → Lobby: `(G, 255) → (G, 0)` — recreate

Use the committed state so rollbacks/predicted round changes don't swap the scene early. Reactions for a transition
frame run first against the scene that is ending (they reset players/crowns and drive persistent UI/effects), then the
new `SceneState` is made and its player entities are created from the committed state; world systems then tick the new
scene. Persistent UI effects (announcements, whiteout, sounds) live outside `SceneWorld`, so they survive the swap.

## Game: local and networked behind one interface

`Game` is an enum, `Local(Timeline)` or `Online(NetGame)`: never both, so there's no mirrored timeline, and no unused
local game behind a session for anything to read or change by mistake. Drawing, input and reactions don't match on it;
they go through its methods:

- `view()`, `committed()`, `map()`, `state_at(frame)`, `events_at(frame)`, `frame()`, `committed_frame()`: from the
  session when online, otherwise the local timeline (whose present is all of them).
- `predicted()`: the state input, bots and joins read (with `map()`).
- `is_online()` / `net()` / `net_mut()`: only UI, console networking commands and session-lost handling ask.
- `local_mut()`: for console commands that change the game in place. `None` online, where they're refused.
- `NetGame::mirror` is gone; input/bots no longer need a mirror `Timeline`.
- `PlayerInputController::tick` takes the state/map it reads instead of `&mut Timeline`.

`rollback`/`Session` keeps owning network history and transport. `core` stays deterministic and independent of
`Timeline`/`NetGame`; the client gets a single live-game interface.

## Web DTO cleanup

Because the PC client can couple rendering to core structs directly:

- remove `PlayerStatePublic` and `PlayerState::to_public`; add core helpers for realised current/target positions
  and pass `&PlayerState` to `PlayerLocal`, `hop_drawing`, reactions;
- replace `ObstaclePublic` with concrete core car/log placement values or row iteration for the visible range;
- drop web-only serde derives (`PlayerStatePublic`, `ObstaclePublic`, `PreciseCoords`, related view types) while
  keeping serde for rollback bincode/checksum, welcome state, settings and test JSON.

## Work plan

1. **Game facade** (done) — `Game` (a local timeline or a `NetGame`), no mirror timeline, input/reactions/
   console/functional-test reads updated, `SceneKey` in core.
2. **Scene container** (done) — `GfxResources` (long-lived shaders/targets/textures) in `gfx.rs`; `SceneWorld`
   (`entities`, props, water/river-life/grass/wear/snow/road-air state) and `SceneState` in `world.rs`;
   `UiState` and `SessionState` in `client.rs`; `Client::tick` replaces `SceneState` when `SceneKey` changes.
3. **DTO removal** (done) — removed `PlayerStatePublic`/`to_public`; players are drawn from core `PlayerState`
   and realised-position helpers; `ObstaclePublic` became `ObstaclePlacement` with named fields; web-only serde
   derives removed from map/view types.
4. **Follow-ups** (done) — removed the redundant per-system `round_id` reset checks inside `WaterState`,
   `GrassField`, `Wear`, `SnowState`, `RoadAirState`, `RiverLife`, and simplified `PropController` to a one-scene
   lifetime.
5. **Verification** (done) — core (79), rollback (23), rollback harness (39) and windows (86) tests; full functional
   suite (28, 2 real-UDP skipped). Since then, `windows/tests/functional/test_lifecycle.py` checks scenes and sessions
   starting, ending and replacing each other, and 26 captures over 7 scenes are identical to `main`'s.

## State after this branch

- `core` stays deterministic and independent of `Timeline`/`NetGame`; `PlayerState::realised_pos`/`realised_target`
  are pure queries, and `ObstaclePlacement` is a per-frame draw value rather than a serialized DTO.
- `Client` has app (`gfx`, UI), session (`Game`, camera, input, reactions, `prev_rules`) and scene (`SceneState` /
  `SceneWorld`) containers. New games and new scenes clean up by construction.
- `web-client` is no longer maintained against this `core` (its wasm JSON API relied on the removed DTOs/serde map
  types).
