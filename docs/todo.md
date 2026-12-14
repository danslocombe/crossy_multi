# To do

Short-term things to pick up, newest last. Bigger plans live in `docs/next-steps.md` (the release),
`docs/online-status.md` (online play) and `docs/players-plan.md` (players through core). Strike things through when
done, and clear them out now and then.

- **Re-record `recorded_3_0`** (14 December). The recording of a real 3-0 game no longer replays since players join
  through core: they appear somewhere else in the lobby, walk into the river and the game never starts. For now
  `bot_game.rtt` (a bot winning a whole game, `test_game.py`) stands in. To redo it: play a full lobby-to-lobby game,
  two players (arrows and wasd), p1 winning 3-0 with some pushing on the way:

  ```
  cargo g -- --record windows/tests/scenes/recorded_3_0.rtt --seed rec1 --start lobby --controllers 2
  ```

  then bring back its test from git (`git show 24f36f8:windows/tests/functional/test_recorded.py`) with the new
  run's ticks (`python windows/tests/functional/rt.py recorded_3_0` prints them). Keep `bot_game` too, or drop it.
- **The lobby river during the winner screen**: block the hop, or drown them? No longer crashes (scene
  `winner_raft`); `@FIXME` in `core/src/map/river.rs`; decision 10 in `docs/next-steps.md`.
- **Drop `net_hops smooth` and `raw`**: constant length hops replaced them (`windows/src/hop_drawing.rs`,
  `PlayerLocal`'s smooth hop fields).
- **Commented-out experiments** in progress: the fish drawing (`river_life.rs`), dust colours (`entities.rs`,
  `create_dust`), `_ = dust` in `client.rs`.
- **Check the Steam build** after big changes: agents build without Steam. `cargo check --features
  publish,demo,steam` from `windows/` (the release link: `prepare_build.bat`).
