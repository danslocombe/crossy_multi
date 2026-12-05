# Multiplayer audit — Crossy Multi

This folder is an outside-eye audit of the multiplayer / rollback system in this
repo, produced by reading the code rather than running it. It exists to help the
next person (you, future-you, or somebody else) understand what is here, why
rollback never felt right, and how to attack it next time.

## Files in this folder

| File | What it covers |
|---|---|
| `01_architecture.md` | The four crates, who owns simulation, who is authoritative |
| `02_rollback_walkthrough.md` | A frame-by-frame trace of how an input actually moves through the system, with the exact code paths |
| `04_test_harness_proposals.md` | Concrete harnesses you could build, ordered by ROI |
| `05_revival_plan.md` | Detailed step-by-step plan to revive the multiplayer, with rollback as a hard constraint. Cold-start friendly. |
| `06_architecture_comparison.md` | Independent reference comparing this codebase's architecture to lock-step, Quake-style, GGPO rollback, snapshot interpolation, etc. Explains why rollback was the right call and what alternatives would look like. |
| `archive/` | Earlier drafts kept around as a record of what the audit *thought* was wrong before getting feedback. `03_bugs_and_flaws_misdiagnosis.md` claimed four "critical" rollback issues that turned out to be either debug instrumentation or non-issues — keep for context, do not trust as a list of fixes. |

## TL;DR

The simulation core (`core/`) is well structured and mostly deterministic. The
rollback machinery in `core/src/timeline.rs` is plausible — it does the right
shape of thing (ring buffer of states, re-simulate forward when a past input
changes). What undermined it is not one big bug but a cluster of smaller issues
that compound:

1. **The reconciliation is one-directional.** When server-confirmed inputs
   arrive, `try_propagate_inputs` only writes them when the local slot is
   `Input::None` — so a local prediction that disagrees with the server is
   *never overwritten*. There is no input-level divergence detection at all.
2. **State-level reconciliation has a hole.** The client compares its frame at
   the server's "last known good" frame, and `rebase`s if they differ. But the
   server's LKG is a fixed `top - 100` frames — if the client is more than 100
   frames out of sync with the server (clock drift, lag spike, pause/unpause),
   `try_get_state` returns `None` and reconciliation is silently skipped.
3. **Inputs depend on local prediction to be sent at the right frame.** The
   client only sets a non-`None` input on frames where its local prediction
   says `can_move()`. If the server's view of `can_move()` differs at that
   frame, the input is dropped server-side, and the client never learns.
4. **`rebase` re-uses local-predicted inputs.** When the client rebases from a
   server LKG snapshot, it replays forward using *its own* old `player_inputs`
   from the discarded timeline. If those local inputs were the source of the
   divergence, the divergence walks right back into the new timeline.
5. **Several supporting features are abandoned mid-build.** `RoundEndPredictor`
   is an empty struct. `InputHistory` in `crossy_server.rs` is unused.
   `client_seen_pushes.rs` has a 2-arg call to a 3-arg `realise_pos`, so the
   web-client almost certainly doesn't compile in its current state.

If I had to point at one root-cause architectural issue: there is **no notion
of an authoritative input timeline**. The server is authoritative on *state*
and broadcasts inputs as a side channel, but it never tells a client "your
predicted input X at frame Y was wrong." It only ever says "here is the state
N frames ago, please match it." Combined with the predict-locally-then-trust
behaviour, this leaves whole classes of divergence that the system is
structurally unable to correct.

## How this audit was done

I read these files in this order: `core/src/lib.rs`, `core/src/timeline.rs`,
`core/src/game.rs`, `core/src/player.rs`, `core/src/player_id_map.rs`,
`web-server/src/main.rs`, `web-server/src/crossy_server.rs`,
`web-client/src/lib.rs`, `web-client/src/round_end_predictor.rs`,
`web-client/src/client_seen_pushes.rs`, `windows/src/main.rs`,
`windows/src/client.rs`, `windows/src/player_local.rs`,
`core/src/telemetry.rs`, `core/src/interop.rs`, `core/src/crossy_ruleset.rs`,
`core/src/map/mod.rs`. I did not run the code or trace logs — every claim
should be verifiable from those sources.
