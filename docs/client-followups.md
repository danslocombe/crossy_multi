# Client follow-ups (after client-lifetimes)

Notes from the client lifetimes work: things to fix or keep in mind, not blockers to the architecture.

## Worth fixing

- **Reactions on a tick that changes scene run against the ending scene** (then `enter_scene` replaces it), so
  world entities they make are discarded (persistent UI effects are safe outside `SceneWorld`). Online, one tick can
  commit several frames, so that includes events of the new scene's first frames. Only cosmetic today (a hop's dust).
  If future gameplay adds a world effect that matters there, decide explicitly which scene should receive it.

## Smaller things

- **`actor_controller` is still Client-level**, not in `SceneWorld`; it's lobby-only and reset in `tick` and
  `install_session`. Harmless, but it is one more persistent exception to the lifetime containers.
- **`web-client` is intentionally out of date** now that core map/DTO serde derives are gone; don't reference-build
  it against this core.
- **Not checked by hand:** `goto flies_bots` from a live flies game, and two real windows over UDP
  (`scripts
et_local.bat`; `RT_NET=1` runs the tests that do).

## Note: predicted outcome and presentation hooks (done)

The `net_outcomes predicted` / `--net-predicted-outcomes`, `net_hops` / `--net-hops` (smooth/raw) and
`--net-input-delay` hooks, plus the `RoundCooldown -> Round` rollback log in `Client::tick`, have been removed.
`NetGame::committed()` always returns the committed frame; hops are drawn with the single constant-length rule for
networked players; the rollback `SessionConfig.input_delay` remains available to the harness/tests only.
