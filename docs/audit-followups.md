# Audit follow-ups

What's left from `docs/code-audit.md` (17 December 2026). Everything the audit found is fixed; this is what came up
on the way.

## Next

- **Logs sometimes missing when river rows are on screen** (`ducks.md`). Not looked at yet: find a seed or a way
  to make it happen.

## Decided, not built

- **Host migration**: none. The coordinator going ends the session; the other windows fall back to a local lobby.
  A "leave session" menu option isn't needed yet (`docs/players-plan.md` step 9).

## Optional

- **Style drift**: tests inline in `core/src/game.rs`, `core/src/map/icy.rs` and `core/src/bitmap.rs` could move to
  sibling `tests.rs` files; closure chains in `core/src/crossy_ruleset.rs`.
- `add_bot` takes at most 6 (`parse_player_count`: the number of devices, right for `start_round`, which binds
  devices); bots don't need devices, so it could allow up to 8 (`MAX_LOCAL_PLAYERS`).
- `ReflectionPrepass` is about 4ms of a 7ms frame (release), mostly its batch flushed to the GPU: worth a look if
  frames get tight (numbers in `docs/code-audit.md`).

## Working copy, not committed

`web-server/Cargo.lock` (46 lines removed: left for now), untracked `.claude/`, `ducks.md` and
`windows/tests/scenes/pause_check.rtt` (the pause recording).
