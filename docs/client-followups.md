# Client follow-ups (after client-lifetimes)

Notes from the client lifetimes work: things to fix or keep in mind, not blockers to the architecture.

## Worth fixing

- **`PlayerLocal::x_flip` is not initialised from core `PlayerState::facing`.** `set_from` sets only player id and
  position. Since scene changes recreate player entities every round, a player that was facing left comes back
  facing right until their next horizontal input/hop, and a bot's antenna is created on the wrong side. Set
  `x_flip` from `state.facing` before creating the antenna.

- **Transition-frame ordering and duplicate player creation.** `Client::tick` calls `create_player_entities` on the
  ending scene, runs reactions, then swaps `SceneState` on a `SceneKey` change and calls `create_player_entities`
  again. Correct today, but:
  - the first call's work on a transition frame is wasted;
  - reactions on a `SceneKey`-changing frame run against the ending scene, so any world entities they create are
    discarded (persistent UI effects are safe outside `SceneWorld`). If future gameplay adds a world effect on a
    transition event (e.g. a death on the last cooldown tick), decide explicitly which scene should receive it.

- **`Client::start_net` bypasses the normal new-session path.** It sets `session.game.net = Some(net)` directly.
  Fine at launch because the client is fresh, but if online play is ever started from inside an existing game, old
  scene/UI/session state would remain. Route it through the same install path as `goto`/new game.

## Smaller things

- **Game.local is unused during networked play.** We removed the mirror timeline, but `Game` still keeps a local
  `Timeline` (state + map) allocated as fallback. Not a correctness issue; making it optional or clearly
  fallback-only would tighten it.
- **Player scene recreation resets buffered input and visual smoothing.** `constant_hop` reset is desirable at a new
  round; `buffered_input` loss on the transition frame is a tiny edge case. If it matters, carry buffered input by
  `PlayerId` in `PlayerInputController` instead of on `PlayerLocal`.
- **`actor_controller` is still Client-level**, not in `SceneWorld`; it's lobby-only and reset in `tick`. Harmless,
  but it is one more persistent exception to the lifetime containers.
- **Stale comments/docs.** The top of `windows/src/net_game.rs` still says the client mirrors the session's present
  into its timeline; that mirror is gone. `docs/rollback.md` may have similar old wording.
- **`web-client` is intentionally out of date** now that core map/DTO serde derives are gone; don't reference-build
  it against this core.
- **Manual live verification not done:** automated core/rollback/harness/windows/functional tests pass, but a real
  `goto flies_bots` from a live flies game and scene-capture comparison were not run separately.

## Note: predicted outcome and presentation hooks (done)

The `net_outcomes predicted` / `--net-predicted-outcomes`, `net_hops` / `--net-hops` (smooth/raw) and
`--net-input-delay` hooks, plus the `RoundCooldown -> Round` rollback log in `Client::tick`, have been removed.
`NetGame::committed()` always returns the committed frame; hops are drawn with the single constant-length rule for
networked players; the rollback `SessionConfig.input_delay` remains available to the harness/tests only.
