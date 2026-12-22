// The live game: a local timeline, or a networked session when one is attached. Drawing and input read it through
// these methods and don't care which; only networking UI/console code looks at net(). With no net, the local
// timeline is the passthrough. See docs/client-lifetimes.md.

use crossy_multi_core::crossy_ruleset::GameConfig;
use crossy_multi_core::events::Event;
use crossy_multi_core::map::Map;
use crossy_multi_core::GameState;
use crossy_rollback::Timeline;

use crate::net_game::NetGame;

pub struct Game {
    // The local game. When net is Some, this is unused: the session owns the live game and its map.
    pub local: Timeline,
    // A networked game (net_game.rs, --net), or None for a local game.
    pub net: Option<NetGame>,
}

impl Game {
    pub fn new_local(config: GameConfig, seed: &str) -> Self {
        Self {
            local: Timeline::from_seed(config, seed),
            net: None,
        }
    }

    // A new local game, replacing any session (callers check is_online() first).
    pub fn replace_local(&mut self, config: GameConfig, seed: &str) {
        self.local = Timeline::from_seed(config, seed);
        self.net = None;
    }

    pub fn is_online(&self) -> bool {
        self.net.is_some()
    }

    // Where things are and how they move (players, hops, the frame's cars and logs): predicted when networked.
    pub fn view(&self) -> &GameState {
        match &self.net {
            Some(net) => net.view(),
            None => self.local.top_state(),
        }
    }

    // Outcomes, from the committed frame when networked, otherwise the local present.
    pub fn committed(&self) -> &GameState {
        match &self.net {
            Some(net) => net.committed(),
            None => self.local.top_state(),
        }
    }

    // What input and bots act on: the predicted present when networked, otherwise the local present.
    pub fn predicted(&self) -> &GameState {
        match &self.net {
            Some(net) => net.peer.predicted(),
            None => self.local.top_state(),
        }
    }

    // Generated ahead of the predicted present, so every row either reads is there.
    pub fn map(&self) -> &Map {
        match &self.net {
            Some(net) => net.peer.session.map(),
            None => self.local.map(),
        }
    }

    pub fn events_at(&self, frame: u32) -> Option<&[Event]> {
        match &self.net {
            Some(net) => net.peer.session.events_at(frame),
            None => self.local.events_at(frame),
        }
    }

    pub fn frame(&self) -> u32 {
        match &self.net {
            Some(net) => net.peer.session.frame(),
            None => self.local.top_frame(),
        }
    }

    pub fn committed_frame(&self) -> u32 {
        match &self.net {
            Some(net) => net.peer.session.committed_frame(),
            None => self.local.top_frame(),
        }
    }
}
