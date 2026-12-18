# Audit follow-ups

What's left from `docs/code-audit.md` (17 December 2026) after the fixes (commits `5dfd838` to `bacee73`).

## Decisions

- **SFX volume**: loading applies `base * volume`, the settings slider `base * volume * 0.5`
  (`windows/src/audio.rs`), so the same setting sounds different before and after touching the slider. Pick one
  gain and use it in both.
- **Leaving an online game**: a networked game's pause menu has no Lobby, and `Client::goto_loby_seed` refuses
  online (audit 4). A real "leave the session" (what happens to your players, the coordinator leaving) is one of
  the online decisions, `docs/players-plan.md` step 9.
- **Style drift** (optional): tests inline in `core/src/game.rs`, `core/src/map/icy.rs` and `core/src/bitmap.rs`
  could move to sibling `tests.rs` files; closure chains in `core/src/crossy_ruleset.rs`. The audit says it's not
  worth doing for its own sake.

## To check by hand

- **Recording across a pause**: the tick count now stands still while paused (`beefa07`), but a recording needs a
  real keyboard. Record a short game with `--record`, pause partway, play it back and check it matches.

## Small, noticed on the way

- `add_bot` and `start_round` take at most 6 (`parse_player_count`: the number of devices). Right for
  `start_round`, which binds devices; `add_bot` could allow up to 8 (`MAX_LOCAL_PLAYERS`).
- `ReflectionPrepass` is about 4ms of a 7ms frame (release), mostly its batch flushed to the GPU. Fine within the
  16.7ms budget; worth a look if frames get tight (numbers in `docs/code-audit.md`).

## Working copy, not committed

Changes that weren't part of this work: comments removed in `core/src/map/mod.rs` and `core/src/map/icy.rs`, 46
lines removed from `web-server/Cargo.lock`, untracked `.claude/` and `ducks.md` (a question about `PlayerIdMap`
using a `Vec`). Keep, commit or revert.
