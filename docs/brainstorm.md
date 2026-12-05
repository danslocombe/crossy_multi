# Brainstorm: party-game ideas

December 2026. Ideas for making Road Toads a short, polished, fun game to play with friends. Not a plan:
`docs/next-steps.md` has the agreed work. Status per idea: **liked** (discussed and wanted), **candidate**,
**prototype** (worth trying behind a flag before committing), **parked**.

## Principles

- **Short and tense.** Playtesting says rounds already feel short and tense; protect that. The creeping screen
  (agreed) keeps them short.
- **Randomness that's visible, announced and funny**, not hidden in the map: players should see the twist
  coming and laugh about it, not feel cheated by it.
- **Build from what's there:** hopping on a grid, pushing, rivers / logs / the raft, ice, the announcer face and
  pinwheel, crowns, the crowd.
- Gameplay (anything that changes who lives) goes in `core`, so it's deterministic and covered by functional
  tests; presentation stays in the client.

## Pushing and blocks: **liked**

- Pushable blocks (and a ball) in the lobby; the same blocks show up in a biome, so the lobby teaches them.
- `origin/lava` (Dec 2024) has a start: `LavaRow`, `PushableBlock`.
- Block Bridge: push blocks into lava or water to make a path; push them away from rivals.

## Minigames: **liked**

Sometimes a round is a minigame instead of the race. A match stays "first to three crowns".

| Minigame | Idea | Builds on |
|---|---|---|
| King of the Raft | Everyone on a raft drifting down a river; last one not pushed off wins. | Raft, lobby river, pushing. Cheapest. |
| Musical Lily Pads | Pads sink when the music stops. | The lobby actors already hop to the music's beat. |
| Block Bridge | Race across lava or water by pushing blocks in. | Lava branch, pushable blocks. |
| Fly Rush | One screen with traffic; most flies eaten in 30s. | Roads, a new pickup. |
| Hot Potato | One toad carries a bomb; bumping someone passes it. | Pushing (as the "bump"). |

## Randomness: **liked**

**Round modifiers**, revealed before the round by the announcer pinwheel spinning like a slot machine; weighted
to get wilder in later rounds. Most are tweaks to existing numbers:

| Modifier | Change |
|---|---|
| Rush Hour | Double traffic. |
| Slippery | Ice everywhere for a stretch. |
| Sinking Logs | Logs sink after a moment. |
| Tiny Toads / Huge Cars | Sprite and hitbox scale. |
| Backwards | Controls inverted. |
| Bouncy | Pushes knock two tiles. |
| Fog / Night | Limited view (rendering work). |

**Pickups with catch-up** (candidate): flies to eat, giving one-shot powers (double hop, shove wave, pass through
one car, a horn that sends a car down the lane behind you). They drop more often near the back of the pack, so
the players behind stay in it, which pairs well with the creeping screen.

**Map events** (candidate, per biome): a train, a stampede, a flood rising, a falling tree across a lane.

## Dead players: **prototype**

Playtesting suggests rounds are short and tense enough that dead players don't need anything to do, so this is
an experiment, not a priority.

- **Revenge carts** (one of the game's original ideas, after Bomberman's "Revenge" mode): on death you're in a
  flying cart riding the edge of the screen (bottom, or the sides), and can throw something on a cooldown: a
  rock that blocks a tile for a few seconds, a gust that pushes, a log onto a river lane. Bomberman lets a cart
  that hits a living player swap back in; that's dramatic but makes rounds longer, so try it as an option.
- Alternatives: ghosts or birds along the top that can honk a car onto a lane; or joining the crowd at the side and
  cheering (screen shake, a lane tint).

Prototype the cart behind a config flag, with a functional test, and see if it makes rounds better or just longer.

## The lobby as a toy box: **liked** (blocks), candidate (rest)

- Pushable blocks and a ball; pushing the ball into the river is a goal (toad football).
- Signposts you hop onto to set up the match: length, modifier frequency, which minigames, bots on or off.
  (The raft already works this way.)
- A practice lane: one road with traffic beside the lobby.
- A podium or trophy shelf with this session's wins; the last winner wears the crown.
- Respawn on the bank instead of removal when you drown in the lobby.
- "Press to join" prompts per free slot.

## Unlocks: **liked** (outfits on winning)

- Outfits or hats unlocked by winning games (there are 9 skins today); outfit switchers in the lobby offer them.
- Unlocks come from playing and winning, never gate gameplay: the save lives on one machine and groups change.

## Biomes: to discuss

See `docs/next-steps.md` section 6. Candidates: lava fields with block bridges (strongest fit, ties into the
lobby blocks), railway / town with trains, swamp with sinking lily pads, night. Biomes in sequence by distance
within a round give each round a difficulty arc; the lobby can remember the furthest biome reached.

## Moments and ceremony: candidate

Mostly polish; this is where "high level of polish" shows.

- **Final elimination slow-mo**: when a round is decided, slow down and zoom on the last death (the cooldown can
  run slower without breaking determinism).
- **End-of-match awards** (Overcooked / Jackbox style): Most Pushes, Closest Call, Hit By Most Cars, Never Got
  Wet. The client already tracks these events for the functional tests.
- Death variety by cause (squash, splash, falling behind), and the crowd reacting to deaths near them.
- Announcer lines with the existing dialogue faces.
- Transitions between rounds (Crunda's transition shader).

## How it could fit together

A match is a run of short rounds. Each round draws a mode (usually the race, sometimes a minigame), a biome, and
maybe a modifier, revealed with the pinwheel. First to three crowns wins; then awards; then back to the toy-box
lobby.
