use crate::game::{CoordPos, PlayerId, Pos};
use crate::skin::PlayerSkin;
use crate::blocks::BlockId;

// What happened in a tick: an output of the simulation next to the new state (Sim::events, GameState::simulate_events),
// for the client's effects (windows/src/reactions.rs), the rollback harness and the functional tests' JSON.
//
// The simulation emits an event where the thing happens and never reads events back: they aren't part of
// GameState, so they're never checksummed or rolled back (a replayed tick makes its events again), and core knows
// nothing about networking. Which events to show when (at once, or once their frame is committed) is the client's
// choice. See docs/reactions.md.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    // A player hops by input, from where they stand (straight after landing counts) towards `to`. pushing: the
    // player the hop pushes, if any.
    Hop { player : PlayerId, from : Pos, to : Pos, pushing : Option<PlayerId> },
    // A player's hop landed on ice and they slide on towards `to`.
    Slide { player : PlayerId, from : Pos, to : Pos },
    // A player is pushed towards `to` by another's hop.
    Pushed { player : PlayerId, by : PlayerId, from : Pos, to : Pos },
    // A player's hop push starts pushing a block from `from` towards `to` (blocks.rs).
    BlockPushed { block : BlockId, by : PlayerId, from : CoordPos, to : CoordPos },
    // A block landed in lava and became a bridge there.
    BlockBridged { block : BlockId, at : CoordPos },
    Death { player : PlayerId, cause : DeathCause },
    // A player joins the game (in a round they're out of it until the next).
    Joined { player : PlayerId },
    // A player is gone from the game: they left, their machine did, or they drowned in the lobby.
    Left { player : PlayerId },
    // A player stood on an outfit switcher in the lobby and took its skin.
    SkinChanged { player : PlayerId, skin : PlayerSkin },
    // A round's countdown starts (rounds from 1), from the lobby or after the last round.
    RoundCountdown { round_id : u8 },
    // The countdown's last seconds, as each starts: seconds_left 2, 1, 0 (shown 3, 2, 1).
    Countdown { round_id : u8, seconds_left : u8 },
    // The countdown's over: go.
    RoundStarted { round_id : u8 },
    // Too few players are left alive: the round's last moments. winner: whoever's alive, if anyone.
    RoundEnded { round_id : u8, winner : Option<PlayerId> },
    // The round's over and its survivor wins it. wins: their wins so far, this one included.
    RoundWon { player : PlayerId, wins : u8 },
    // A player has won enough rounds to win the game.
    GameWon { player : PlayerId },
    // Back to the lobby after a game.
    BackToLobby,
    // The flies minigame (flies.rs): a player eats a fly on pos (with their tongue or their body).
    FlyCaught { player : PlayerId, pos : CoordPos },
    // A player takes the prize, from where it was (from: who had it, None if it was loose).
    PrizeTaken { player : PlayerId, from : Option<PlayerId>, pos : CoordPos },
    // A tongue yanks a player from one tile to another: another player's (by), or their own reaching a wall (None).
    Yanked { player : PlayerId, by : Option<PlayerId>, from : CoordPos, to : CoordPos },
    // The time's up with the prize loose: the first to take it wins.
    Overtime,
    // The flies minigame's clock shows seconds_left now (rounded up, so the last is 1; 0 is the end).
    FliesClock { seconds_left : u16 },
}

// Why the rules killed a player (crossy_ruleset::kill_cause).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeathCause {
    // Hit by a car (where they stand, or where they're hopping to).
    Car,
    // In a river, or the lobby's.
    River,
    // Carried off the side of the screen on a log.
    CarriedOff,
    // Fallen too far below the bottom of the screen.
    BelowScreen,
    // Hopped or was pushed into unfilled lava in a block stage.
    Lava,
    // Pushed by a block into a wall, another block, another player or the stage edge.
    Crushed,
}
