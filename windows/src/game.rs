// The live game: a local timeline, or a networked session. Never both: going online or back replaces the whole Game
// (Client::install_session), so there's no local game left behind a session for anything to read or change by mistake.
// Drawing, input and reactions read it through these methods and don't care which it is; code for one kind (console
// commands that change the game in place, networking UI) asks for it with local_mut or net. See docs/client-lifetimes.md.

use crossy_multi_core::crossy_ruleset::GameConfig;
use crossy_multi_core::events::Event;
use crossy_multi_core::map::Map;
use crossy_multi_core::GameState;
use crossy_rollback::{PeerId, Timeline};

use crate::net_game::NetGame;

pub enum Game {
    Local(Timeline),
    // net_game.rs, --net.
    Online(NetGame),
}

impl Game {
    pub fn new_local(config: GameConfig, seed: &str) -> Self {
        Self::Local(Timeline::from_seed(config, seed))
    }

    pub fn is_online(&self) -> bool {
        matches!(self, Self::Online(_))
    }

    pub fn local_mut(&mut self) -> Option<&mut Timeline> {
        match self {
            Self::Local(timeline) => Some(timeline),
            Self::Online(_) => None,
        }
    }

    pub fn net(&self) -> Option<&NetGame> {
        match self {
            Self::Local(_) => None,
            Self::Online(net) => Some(net),
        }
    }

    pub fn net_mut(&mut self) -> Option<&mut NetGame> {
        match self {
            Self::Local(_) => None,
            Self::Online(net) => Some(net),
        }
    }

    // This window's peer in a networked game (its players are its own).
    pub fn local_peer(&self) -> Option<PeerId> {
        match self {
            Self::Local(_) => None,
            Self::Online(net) => Some(net.peer.local_peer()),
        }
    }

    // Where things are and how they move (players, hops, the frame's cars and logs): predicted when networked.
    pub fn view(&self) -> &GameState {
        match self {
            Self::Local(timeline) => timeline.top_state(),
            Self::Online(net) => net.view(),
        }
    }

    // Outcomes, from the committed frame when networked, otherwise the local present.
    pub fn committed(&self) -> &GameState {
        match self {
            Self::Local(timeline) => timeline.top_state(),
            Self::Online(net) => net.committed(),
        }
    }

    // What input and bots act on: the predicted present when networked, otherwise the local present.
    pub fn predicted(&self) -> &GameState {
        match self {
            Self::Local(timeline) => timeline.top_state(),
            Self::Online(net) => net.peer.predicted(),
        }
    }

    // Generated ahead of the predicted present, so every row either reads is there.
    pub fn map(&self) -> &Map {
        match self {
            Self::Local(timeline) => timeline.map(),
            Self::Online(net) => net.peer.session.map(),
        }
    }

    // The state after a frame and what happened in it, while they're kept.
    pub fn state_at(&self, frame: u32) -> Option<&GameState> {
        match self {
            Self::Local(timeline) => timeline.state_at(frame),
            Self::Online(net) => net.peer.session.state_at(frame),
        }
    }

    pub fn events_at(&self, frame: u32) -> Option<&[Event]> {
        match self {
            Self::Local(timeline) => timeline.events_at(frame),
            Self::Online(net) => net.peer.session.events_at(frame),
        }
    }

    pub fn frame(&self) -> u32 {
        match self {
            Self::Local(timeline) => timeline.top_frame(),
            Self::Online(net) => net.peer.session.frame(),
        }
    }

    pub fn committed_frame(&self) -> u32 {
        match self {
            Self::Local(timeline) => timeline.top_frame(),
            Self::Online(net) => net.peer.session.committed_frame(),
        }
    }
}

#[cfg(test)]
mod tests;
