// A networked game's other peers in this process (--net-loopback, and every networked functional test): each a
// NetPeer of its own (crossy_rollback: what a machine of the game does with its session) with a bot playing its
// player (it joins at the start, as a bot), linked to this window's session by queues of encoded messages
// instead of a UDP socket. NetGame still puts everything to and from them through its fake conditions (delay,
// jitter, loss, outages), so they act like other machines on that link; between themselves they talk at once.
//
// Nothing here reads a clock: every peer updates once a tick, in step, so a run plays out the same at any
// speed. What that leaves out is a real socket and peers drifting apart (the rollback harness's drift scenarios).

use crossy_multi_core::bot::{Bot, BotSearch};
use crossy_multi_core::{GameState, Join, PlayerId, PlayerInputs};
use crossy_rollback::{player_id, NetPeer, PeerId, SessionConfig};

struct LoopbackPeer {
    peer: usize,
    net: NetPeer,
    bot: Bot,
    asked_to_join: bool,
    // Encoded messages to it, (from, bytes), taken in on its next update.
    inbox: Vec<(usize, Vec<u8>)>,
    // The tick it stops dead (net_stop).
    stop_at: Option<u64>,
}

pub struct Loopback {
    // The window's own peer, which isn't in peers.
    local_peer: usize,
    peers: Vec<LoopbackPeer>,
    search: BotSearch,
    // Encoded messages to the window's peer: (from, bytes).
    to_local: Vec<(usize, Vec<u8>)>,
    outgoing: Vec<(PeerId, Vec<u8>)>,
    gone: Vec<PlayerId>,
    // Ticks since the start (for stop).
    tick: u64,
}

impl Loopback {
    // Every peer of the session but local_peer, each with a bot on its first slot's player. Their sessions are set
    // up like the window's (NetGame::start): the same peers, start state, map seed, founders and disconnect timeout;
    // a founder starts the session, the others join it.
    pub fn new(local_peer: usize, peer_count: usize, start_state: &GameState, map_seed: u32, founders: &[PeerId], disconnect_timeout: u32) -> Self {
        let mut peers = Vec::new();
        for p in 0..peer_count {
            if p == local_peer {
                continue;
            }
            let mut config = SessionConfig::new(PeerId(p as u8), peer_count);
            config.disconnect_timeout = disconnect_timeout;
            let net = if founders.contains(&PeerId(p as u8)) {
                NetPeer::new(config, start_state.clone(), map_seed, founders)
            }
            else {
                NetPeer::join(config, map_seed)
            };
            let player_id = player_id(PeerId(p as u8), 0);
            peers.push(LoopbackPeer {
                peer: p,
                net,
                bot: Bot::new(player_id, crate::bot_config::bot_config().to_params()),
                asked_to_join: false,
                inbox: Vec::new(),
                stop_at: None,
            });
        }

        Self {
            local_peer,
            peers,
            search: BotSearch::new(),
            to_local: Vec::new(),
            outgoing: Vec::new(),
            gone: Vec::new(),
            tick: 0,
        }
    }

    // Stops a peer dead after this many more ticks, as if its machine had crashed (net_stop): it takes nothing in
    // and sends nothing after. False if there's no such peer here.
    pub fn stop(&mut self, peer: usize, after_ticks: u64) -> bool {
        for loopback_peer in self.peers.iter_mut() {
            if loopback_peer.peer == peer {
                loopback_peer.stop_at = Some(self.tick + after_ticks);
                return true;
            }
        }
        false
    }

    // A message from the window's peer (already through NetGame's fake conditions).
    pub fn send(&mut self, to: usize, bytes: &[u8]) {
        for peer in self.peers.iter_mut() {
            if peer.peer == to {
                peer.inbox.push((self.local_peer, bytes.to_vec()));
            }
        }
    }

    // What the peers have sent the window's peer since last time, for NetGame to take in through its fake
    // conditions.
    pub fn take_arrived(&mut self, out: &mut Vec<(usize, Vec<u8>)>) {
        out.append(&mut self.to_local);
    }

    // One update of every peer: take in what's arrived, let its bot choose from its own (predicted) state, update,
    // and send.
    pub fn tick(&mut self) {
        self.tick += 1;
        let params = crate::bot_config::bot_config().to_params();
        let mut sent: Vec<(usize, usize, Vec<u8>)> = Vec::new();
        for peer in self.peers.iter_mut() {
            if let Some(stop_at) = peer.stop_at {
                if self.tick >= stop_at {
                    peer.inbox.clear();
                    continue;
                }
            }
            for (from, bytes) in peer.inbox.drain(..) {
                peer.net.receive(PeerId(from as u8), &bytes);
            }

            peer.bot.params = params;
            let mut inputs = PlayerInputs::default();
            let input = self.search.think(&mut peer.bot, peer.net.predicted(), peer.net.session.map());
            inputs.set(peer.bot.player_id, input);
            if !peer.asked_to_join {
                peer.asked_to_join = true;
                inputs.joins.push(Join { player: peer.bot.player_id, bot: true });
            }
            peer.net.update(&inputs, &mut self.gone);

            peer.net.drain_outgoing(&mut self.outgoing);
            for (to, bytes) in self.outgoing.drain(..) {
                sent.push((peer.peer, to.0 as usize, bytes));
            }
        }

        for (from, to, bytes) in sent {
            if to == self.local_peer {
                self.to_local.push((from, bytes));
            }
            else {
                for peer in self.peers.iter_mut() {
                    if peer.peer == to {
                        peer.inbox.push((from, bytes));
                        break;
                    }
                }
            }
        }
    }
}
