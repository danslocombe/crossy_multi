# Multiplayer architecture comparison

This is an independent reference document. It exists to give you (and anyone
else looking at this codebase) the vocabulary and trade-offs to talk about
networked-game design without needing to recurse into specific frameworks
or library docs. It's tilted toward the use-cases relevant here — small
player counts, real-time, deterministic-ish, dependent on input timing —
but tries to cover the full landscape.

## The dimensions you actually choose between

When you say "multiplayer architecture", you're picking points on five
roughly-orthogonal axes. Most named architectures (lock-step, GGPO,
Quake-style, etc.) are particular combinations of these.

### Axis 1: Authority

Who decides what *actually happened*?

- **Server-authoritative**: a designated server runs the canonical
  simulation. Clients send intents (inputs), receive results. Anti-cheat
  comes for free. Used by ~every modern shooter, MMO, MOBA.
- **Peer-authoritative / lock-step**: every peer simulates the full game,
  inputs from all peers are synchronized, and determinism guarantees they
  agree. No cheat resistance unless you also use spectator-replay
  validation. Used by RTS games (StarCraft, AoE, Civ), early multiplayer
  for low-bandwidth reasons, and *most* fighting games (rollback netcode).
- **Hybrid**: server-authoritative for state, peer-to-peer for input
  exchange. Rare.

### Axis 2: Where prediction happens

How does each peer/client decide what to render *right now* versus what
it knows for certain?

- **No prediction**: render what the server tells you, possibly with
  interpolation between snapshots. Input lag = full RTT.
- **Client-side prediction**: the local player's actions are simulated
  locally and rendered immediately. Other players are rendered from
  server snapshots (often interpolated). Input lag for own actions ≈ 0.
- **Full local simulation**: the local client simulates everything,
  including remote players (using transmitted inputs). Other players'
  visible position lags by RTT/2 or rollback corrects for it.

### Axis 3: How disagreements are resolved

When the local prediction diverges from authoritative truth, what happens?

- **Snap correction**: teleport the local thing to its true position. Bad
  visually but cheap.
- **Smooth correction**: lerp the local thing toward the true position
  over several frames. Visually nice but wrong-feeling for discrete-input
  games.
- **Rollback**: restore the local simulation to the last known-good
  state and replay forward with corrected inputs. Visually identical to
  having had the right inputs all along, when correct. Computationally
  expensive (re-simulate N frames per correction).
- **Discard**: drop the local prediction, accept the authoritative result.
  Used when the local prediction was for "what would happen if this
  fired" and the answer is "nothing" — e.g. weapons that didn't fire.

### Axis 4: Input handling

How does an input get from a player's hand into the simulation?

- **Direct**: input applied locally on the frame it arrived. Combined with
  rollback or prediction.
- **Input delay**: input is buffered for N frames before being applied,
  giving a window for the input to reach all peers before the simulation
  needs it. Lock-step games use this. The N is your input lag.
- **Server-resolved**: input is sent to server, server applies it on
  arrival, result is broadcast. Input lag = full RTT.

### Axis 5: Determinism level required

- **Strict bit-determinism**: all peers running the same inputs produce
  byte-for-byte identical state. Required for lock-step. Hard with
  floating-point, easy with integer math.
- **Convergent determinism**: states agree at periodic checkpoints; small
  drift between is acceptable as long as it's correctable. This codebase.
- **No determinism**: server is canonical, clients are observers.
  No constraint on simulation reproducibility.

## The canonical architectures

These are well-known points in the design space. Each describes what it
picks on each axis.

### Lock-step / Deterministic peer-to-peer
- Authority: peer
- Prediction: full local sim, all peers compute the same thing
- Resolution: peers must never disagree (so no resolution needed)
- Input handling: input delay (N frames, typically 3-10)
- Determinism: strict bit-determinism

**Examples:** Age of Empires, StarCraft, most older RTS, Worms.

**Why it works:** RTS games have hundreds of units; sending state for all
of them is too much bandwidth. Sending just inputs (5 keys per player per
second) is cheap. Determinism makes peers agree without server arbitration.

**Why it's not for Crossy:** input delay is the whole input lag. A
60Hz game with 100ms RTT needs ~6 frames input delay just to ensure all
peers have the input before they need it. That's 100ms of input lag — too
much for pushing/lillipad-jumping. RTS players don't notice because their
unit takes 2 seconds to respond anyway.

### Rollback netcode (GGPO-style)
- Authority: peer (typically)
- Prediction: full local sim with predicted inputs from remote peers
- Resolution: rollback + replay when remote inputs disagree with prediction
- Input handling: direct (own inputs immediately, predicted for remote)
- Determinism: strict bit-determinism

**Examples:** Street Fighter, Guilty Gear, Skullgirls, indie fighters.

**Why it works:** fighting games have ≤2 players, ≤8 buttons, and need
sub-frame input feel. Rollback hides RTT entirely if the predictions are
right (most frames have no buttons pressed, so "predict no input" is
correct ~95% of the time). When wrong, you re-simulate ≤7 frames, which
is fast. Visual artifacts (a punched character "appearing" to have moved
because the punch landed earlier than the local client predicted) are
acceptable in fighting games.

**Why it's relevant to Crossy:** the constraints are similar. Few players,
discrete inputs, latency-sensitive interactions (push timing). The
fighting-game prediction heuristic ("predict no input") works well here
because most frames a player isn't pressing anything new. The artefact
("the other player suddenly appears one square further") is also
acceptable because the camera doesn't follow them tightly.

**Limitations:** real GGPO-style is peer-to-peer. Doesn't scale past ~4
peers (mesh communication and bit-determinism become hard with more).
Server-authoritative variants exist but lose some of the simplicity.

### Server-authoritative with client prediction (Quake / Source)
- Authority: server
- Prediction: client-side prediction of own actions; remote players
  rendered from server snapshots (interpolated)
- Resolution: smooth or snap correction when server disagrees with local
  prediction
- Input handling: direct for own actions, server-resolved for everything
  else
- Determinism: convergent (server is canonical, clients converge)

**Examples:** Quake III, Half-Life, all Source games (Counter-Strike, TF2),
~all modern shooters, ~all MOBAs.

**Why it works:** the server runs the simulation; clients are visualizers
with input-feel for their own player. The server snapshot includes "your
predicted state at frame N said X, my actual state at frame N said Y" and
the client smoothly corrects.

**Why it's relevant to Crossy:** widely understood, well-documented, lots
of references (Valve's "Latency Compensating Methods in Client/Server
In-game Protocol Design and Optimization" is the classic). The cost is:
"render what other players are doing" lags by ~100ms (the interpolation
buffer). For shooters that's fine because aiming compensates. For Crossy,
"the other player is actually 100ms ahead of where you see them" means
you can't time pushes against where they appear to be. **This is why the
user reports the game feels bad with non-rollback approaches.**

### Snapshot interpolation only (no prediction)
- Authority: server
- Prediction: none (clients are pure renderers)
- Resolution: just render whatever snapshot is current
- Input handling: server-resolved
- Determinism: not required

**Examples:** Quake World (the original Quake but with a server), early
MMOs.

**Why it's not for Crossy:** input lag is full RTT. Disqualifying.

### Frame-perfect sync / GGPO with rollback over server
- Authority: server (logically) but with rollback semantics
- Prediction: full local sim with predicted remote inputs + server LKG
  state for hard correction
- Resolution: rollback + replay; server LKG is ground truth on disagreement
- Input handling: direct; inputs are forwarded by server
- Determinism: convergent (server canonical at LKG)

**Examples:** This codebase. Also some indie multiplayer titles. The
"netcode" of Smash Ultimate online is described in fan analyses as
something like this. Halo Infinite Slipspace netcode reportedly does
something similar.

**Why it works (when it does):** combines fighting-game input feel with
shooter-style server authority. The server can authoritatively decide
"this push happened" even if peers disagreed. The client gets fighting-
game-quality input response for its own actions.

**Why it's hard:** every problem of both worlds. Need bit-determinism
across peers. Need state reconciliation when prediction is wrong. Need
clock estimation (or equivalent frame sync). Need to handle joins, leaves,
and reconnects without breaking the timeline. Lots of moving parts.

## Where this codebase sits

You're at "frame-perfect sync" / "rollback over server."

Concretely:
- Authority: server-authoritative (`web-server::Server` runs canonical
  simulation, broadcasts LKG snapshots).
- Prediction: clients run full local sim of all players. Remote players are
  predicted as "no input" (which is correct on most frames).
- Resolution: rollback + replay (`Timeline::try_propagate_inputs`,
  `Timeline::simulate_up_to_date`, `Timeline::rebase`).
- Input handling: direct local, forwarded to server, server includes them
  in LKG snapshots so they propagate to other clients.
- Determinism: convergent — `core/src/game.rs::simulate` aims for bit-
  determinism but uses some floats (`dan_lerp`, lillipad x).

This is a defensible choice for the game. The user's "I tried non-
rollback and the game feel was bad" experience is exactly what theory
predicts: discrete-input grid games with timing-dependent interactions
(pushes) are GGPO's bread and butter.

The complications are also expected. This architecture is *the hardest*
multiplayer model to get right because it has the union of every other
model's failure modes. Most teams that go this route have one engineer
spend a year shipping it.

## Adjacent designs worth considering

These are points in the design space close to where this codebase sits,
ordered by how much they'd change the game.

### Lock-step + small input delay (3-5 frames)
**Change:** drop server authority entirely. Two clients exchange inputs
P2P. Each client buffers inputs for N frames before applying. Server just
relays inputs (or use WebRTC P2P).

**Pros:** simplest architecture in the rollback family. No state to sync
— peers are always in lock-step. Input delay is fixed and predictable.

**Cons:** input lag = N frames. With N=5 that's 83ms — borderline for
this game. Doesn't handle joins / leaves gracefully.

**Verdict:** worth prototyping for the 2-player case. If 80ms input
delay feels acceptable, this is dramatically simpler than the current
architecture.

### Rollback netcode without LKG snapshots
**Change:** keep the timeline + try_propagate_inputs, but the server only
relays inputs (timestamped with frame_id) to other clients. Clients don't
receive state snapshots; they trust that with the same inputs they'll
arrive at the same state.

**Pros:** much smaller wire format — 4 bytes per input vs full state
snapshot. Eliminates a whole class of "client and server's notion of
state diverged" bugs.

**Cons:** requires strict bit-determinism. `dan_lerp` / floats become a
hard problem. Joining mid-game requires a full state transmission for the
first frame anyway.

**Verdict:** would simplify reconciliation but adds a determinism-
verification burden. Worth considering if you're willing to put all
floats behind integer-math wrappers.

### Server-authoritative with prediction, no rollback (Quake-style)
**Change:** same as today but instead of rollback, the client smoothly
lerps its position toward the server-confirmed state when there's a
disagreement.

**Pros:** much simpler client. No timeline buffer needed. No
`try_propagate_inputs`, no `rebase`.

**Cons:** the user's stated problem. Pushes feel imprecise because you're
seeing the other player ~100ms behind their actual position.

**Verdict:** rejected by the user, for the right reason.

### Hybrid: rollback for own player only, server-state for others
**Change:** client-side rollback on the local player (predict, replay
own inputs). Other players are rendered from server snapshots with
interpolation. Push interactions are server-resolved with display delay.

**Pros:** much simpler than full rollback. Local player feels great.
Implementation is just "Quake with rollback for own actions" — well-
trodden ground.

**Cons:** push timing against other players is still RTT-bound. If
that's the core game-feel issue, this doesn't help.

**Verdict:** depends on what specifically feels bad. If it's "the other
player teleported when I tried to push them" → this doesn't help. If
it's "my own movement lagged" → this works fine.

### Pure peer-to-peer with WebRTC
**Change:** clients connect directly to each other via WebRTC data
channels, no server in between (or server only as a signaling /
matchmaking endpoint).

**Pros:** lowest possible latency (cuts out a server hop). Standard for
real-time browser P2P.

**Cons:** no server arbitration → can't easily detect cheating. NAT
traversal sometimes fails (need a TURN server fallback). Deployment is
more complex even when it works.

**Verdict:** worth considering if you ever go peer-authoritative.
Combined with rollback this is essentially "browser GGPO."

## Practical decision criteria for this game

Given that we want:
- 2-8 players (4 typical)
- Real-time at 60Hz
- Discrete grid input
- Latency-sensitive interactions (push, lillipad-jumping)
- Web-deliverable
- Anti-cheat reasonable but not paranoid (it's a casual party game)

The current architecture is probably right *if you can get it stable*.
The two genuinely-different alternatives worth considering are:

1. **P2P rollback (WebRTC + lock-step)** for the 2-player case. If most
   sessions are 1v1, you can avoid the entire server-sync problem.
2. **Hybrid rollback** for the 4+ player case. Client-side rollback for
   own player, server-canonical (with display delay) for others. Push
   interactions become server-resolved, which means a small visual lag
   on push outcomes but no desync.

Neither is necessarily better than what's here. They're alternatives if
the current path stays painful.

## Suggested reading

Industry references that informed this comparison:

- Valve, **"Latency Compensating Methods in Client/Server In-game
  Protocol Design and Optimization"** (2001, often called "the Valve
  netcode paper"). Describes Quake/Source-style architecture in detail.
- **GGPO documentation** (ggpo.net, archived but findable). Describes
  rollback netcode for fighting games.
- Yossi Sela, **"What Every Programmer Should Know About SOLID
  Game Networking"** — broad overview of trade-offs.
- Glenn Fiedler, **gafferongames.com** — the canonical blog for game
  networking concepts. The "Networked Physics" series is gold.
- Paul Firth, **"1500 Archers on a 28.8: Network Programming in Age of
  Empires and Beyond"** (1999) — historical, but the original lock-step
  paper.

Closer to home:
- Skullgirls + Lab Zero's GitHub for ggpo-c (when it was open). Real
  rollback code in C.
- Croteam (Serious Sam) blog posts on their netcode — useful for "small
  team, server-authoritative-with-prediction" perspective.

None of these will tell you exactly what's wrong with this codebase. But
they'll give you the vocabulary to read the code with the right mental
model and they'll tell you what trade-offs you've signed up for.
