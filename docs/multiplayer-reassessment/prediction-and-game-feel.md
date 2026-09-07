# Prediction, rollback correctness, and game feel

Follow-up to the [source review](README.md).

## The criterion is feel, not merely correctness

The owner's priority is explicit:

> The game feel is the most important thing, it is possible that this will just
> never work if it doesnt feel great.

Do not treat online play as a requirement that justifies changing the defining
local feel. There are two independent questions:

1. Does the implementation reconstruct the correct result from the agreed inputs?
2. Does the experience remain enjoyable when previously displayed predictions
   turn out to be wrong?

The first can be solved without making the second acceptable. Conversely, a bad
online session is not by itself evidence that rollback was implemented
fundamentally incorrectly.

## Predict no new command, not no motion

The intuition behind the existing prediction is sound.

In a held-button input model, repeating the last input often means keeping a
button held. In Road Toads' hop-command model, repeating the last nonempty input
would issue another hop whenever movement permits it.

Those are different representations. The appropriate conservative prediction
here is:

> Let already-started simulation behaviour continue, but do not invent a new
> remote button press.

`Input::None` does this. `PlayerState::tick_iterate` advances a move's timer,
finishes its movement, and handles resulting simulation behaviour even with no
new command. It does not freeze the frog at its last observed coordinates.

A remote frog halfway through a hop continues that hop. A stationary frog does
not begin another hop until a command becomes known. Automatic ice sliding is
also simulation state, not evidence that a fresh direction command was received.

This is analogous in intent to predicting unchanged controls, but it is not
literally identical to repeating the last encoded input value. The correct
prediction depends on whether an input encodes a button state or an event.

Source: `core\src\player.rs:83-145`.

## Is the rollback fundamentally wrong?

The defensible conclusion is:

> The central predict/save/restore/replay mechanism and the neutral-command
> prediction choice are reasonable. There are concrete implementation bugs and
> incomplete contracts around them.

It would be too strong to conclude that no implementation fault ever existed.
The identity collision is old, and current replay has lifecycle defects.
Cross-platform determinism and every gameplay transition have not been
exhaustively established.

However, the supposed fundamental mistakes identified in some earlier notes are
not established mistakes:

- Replaying original local commands is expected.
- Keeping an immutable command when its physical outcome changes is expected.
- Correcting a prediction of no remote command with a newly arrived command is
  expected.
- Predicting the entire interacting world is coherent for players who push one
  another.

There is no finding that requires abandoning the basic model.

## What `top - 100` does and does not mean

Keep four quantities separate:

| Quantity | Meaning |
|---|---|
| Input delivery age | How many simulation frames pass before another participant receives a command. |
| Input delay | How long local application is deliberately postponed after sampling a command. |
| Recovery baseline age | How far behind the server the full reconciliation snapshot sits. |
| Late-input acceptance limit | How old a command may be before the authority refuses to change history for it. |

The current 100-frame number selects the recovery baseline. It does not impose
100 frames of input delay and does not make ordinary commands wait 100 frames
before correction. Those commands can be incorporated as soon as they arrive.

Using a large conservative baseline while prototyping is reasonable. Likewise,
refusing to rewind for inputs from a badly stalled client is a reasonable policy.
The source review's objection is not that a one-second cutoff would be harsh.
It is that the current code does not enforce such a cutoff, and the snapshot's
age alone does not enforce it.

For example, a design could refuse commands more than roughly 60 frames old while
publishing a baseline 100 frames old. Subject to correct lifecycle handling and
the exact frame convention, that gives the baseline a conservative margin behind
the oldest accepted command.

When applying such a policy, distinguish the age of a command from the time
since the last packet. A client can send fresh packets containing stale commands.
Define the frame boundary explicitly, finalize missing commands according to the
chosen policy, and reconcile rejected local predictions rather than silently
claiming their commands took effect.

The outage allowance is also not a promise of pleasant one-second prediction.
It can be an exceptional recovery policy while normal play targets much shorter
delivery delays.

Sources: `web-server\src\crossy_server.rs:258-306,353-375`,
`core\src\timeline.rs:212-275`.

## The remaining uncertainty is about interactions

Neutral-command prediction avoids inventing remote actions. It cannot eliminate
the need to revise history when the other player really did press something.

Consider two frogs approaching the same space. Locally, each player may have
already seen their own move succeed before learning of the other's command. The
agreed replay can determine the result, but it cannot make both earlier
impressions true.

The relevant question is not just how frequently a predictor is right. In a
discrete-command game, many frames may have no new command, yet a single wrong
prediction at the moment of a push can matter much more than all of those correct
quiet frames.

For this game, inspect the size and legibility of corrections around pushes,
escapes, and death. Ordinary unobstructed hopping is not enough to establish
acceptable online feel.

The hop animation lasts approximately 117 ms, while push resolution occurs when
the initiating movement is evaluated. This makes the amount of interaction
already missed when an input arrives particularly relevant.

Sources: `core\src\player.rs:83,178-205`,
`core\src\game.rs:361-391`.

## What not to change prematurely

Start by preserving the existing controls and push timing, with no added input
delay as the baseline. Examine controlled end-to-end input delivery delays, for
example 2, 4, 6, and 8 simulation frames, including interactions rather than only
movement in open space. These are evaluation points, not measured viability
thresholds or Internet RTT specifications.

Input delay and additional anticipation frames are available tradeoffs, not
mandatory fixes. If they remove what makes the game enjoyable, declining that
tradeoff is legitimate.

Similarly, do not substitute speculative repeated hopping or an opponent AI just
to make remote frogs appear more active. That changes which actions are
invented, not whether prediction errors exist.

One specific control-policy question remains: if a buffered direction is supposed
to survive a forced push, the buffer should be represented in replayable state.
The current browser consumes its buffer outside the simulation according to
predicted `can_move()`. Moving that buffer into simulation would be about
preserving the intended control semantics, not changing the prediction model.

Source: `web-client\src\lib.rs:259-294`.

The unresolved question is whether correctly reconciled, short-delay interactions
still feel like Road Toads. The source review does not establish that they cannot,
and it does not establish that they will.
