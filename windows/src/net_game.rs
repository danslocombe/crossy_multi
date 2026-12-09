// A networked game: this window is one peer of a rollback session (crossy_rollback, docs/rollback.md), talking
// to the other windows over UDP. Dev only for now: launched with --net (see launch_args.rs), everyone in the
// session from the start (no lobby joining yet), straight into a round.
//
// The session owns the real game state. Each tick, Client::tick gives it this window's player's input (the
// usual devices and buffering, or a bot), and shows the session's present in the client's own timeline, which
// everything else draws from. A rollback just changes what's shown next.

use std::net::{SocketAddr, UdpSocket};

use crossy_multi_core::crossy_ruleset::{AliveState, GameConfig};
use crossy_multi_core::{CoordPos, GameState, Input, PlayerId, Pos};
use crossy_rollback::{Message, PeerId, PeerInput, Roster, Session, SessionConfig, COORDINATOR, MAX_PEERS};

use crate::input::InputDevice;

#[derive(Debug, Clone)]
pub struct NetArgs {
    // This window's peer: an index into peers (0 is the coordinator).
    pub local_peer: usize,
    // Every peer's address, the same list in every window.
    pub peers: Vec<SocketAddr>,
    // Fake network conditions on what this window sends (one way): each message held delay_ms plus up to
    // jitter_ms, or dropped (loss is a chance, 0 to 1).
    pub delay_ms: u32,
    pub jitter_ms: u32,
    pub loss: f32,
    // This window's player is a bot instead of a device.
    pub bot: bool,
    // Show other players' deaths as soon as they're predicted (see NetGame::shown_alive_state) instead of once
    // they're certain.
    pub instant_deaths: bool,
    // Draw other windows' late hops as they are (jumping in partway) instead of smoothed (PlayerLocal).
    pub raw_hops: bool,
    pub device: InputDevice,
}

// How often the status line goes to the console (ticks).
const STATUS_INTERVAL: u64 = 120;

const MS_PER_TICK: f32 = 1000.0 / 60.0;

pub struct NetGame {
    pub session: Session,
    pub roster: Roster,
    pub local_peer: usize,
    pub local_player: PlayerId,
    pub args: NetArgs,

    socket: UdpSocket,
    // Messages held back to fake a slower network: (send on tick, to peer, bytes).
    held: Vec<(u64, usize, Vec<u8>)>,
    tick: u64,
    rng: u64,
    heard: [bool; MAX_PEERS],
    lost_session: bool,
    last_desyncs: u32,

    outgoing: Vec<(PeerId, Message)>,
    receive_buffer: Vec<u8>,
    sent_bytes: u64,
    sent_messages: u64,
    received_messages: u64,
}

// Network lines go to the in-game console (backtick; on screen with --debug) and the terminal that launched it.
fn log_info(line: &str) {
    if crate::console::initialized() {
        println!("{}", line);
    }
    crate::console::info(line);
}

fn log_err(line: &str) {
    if crate::console::initialized() {
        println!("Error: {}", line);
    }
    crate::console::err(line);
}

impl NetGame {
    // Every window builds the same start state: one player per peer by the start line, the lobby bypassed (the
    // round's countdown starts at once).
    pub fn start_state(roster: &Roster) -> GameState {
        let mut config = GameConfig::default();
        config.bypass_lobby = true;
        let mut state = GameState::new(config);
        let mut x = 7;
        for slots in roster.peers.iter() {
            if let Some(player_id) = slots[0] {
                state = state.add_player(player_id, Pos::Coord(CoordPos::new(x, 12)));
                x += 2;
            }
        }
        state
    }

    pub fn start(args: &NetArgs, map_seed: u32) -> Result<Self, String> {
        let peer_count = args.peers.len();
        if peer_count < 2 || peer_count > MAX_PEERS {
            return Err(format!("--net-peers needs 2 to {} addresses, got {}", MAX_PEERS, peer_count));
        }
        if args.local_peer >= peer_count {
            return Err(format!("--net {} isn't one of the {} peers", args.local_peer, peer_count));
        }

        let socket = match UdpSocket::bind(args.peers[args.local_peer]) {
            Ok(socket) => socket,
            Err(e) => return Err(format!("couldn't listen on {}: {}", args.peers[args.local_peer], e)),
        };
        if let Err(e) = socket.set_nonblocking(true) {
            return Err(format!("couldn't make the socket non-blocking: {}", e));
        }

        let roster = Roster::simple(peer_count, 1);
        let mut founders = Vec::new();
        for p in 0..peer_count {
            founders.push(PeerId(p as u8));
        }

        let mut config = SessionConfig::new(PeerId(args.local_peer as u8), roster.clone());
        // Windows started by hand can be a while apart: don't drop a peer that hasn't started yet.
        config.disconnect_timeout = 60 * 30;
        let session = Session::new(config, Self::start_state(&roster), map_seed, &founders);

        Ok(Self {
            session,
            local_player: roster.peers[args.local_peer][0].unwrap(),
            roster,
            local_peer: args.local_peer,
            args: args.clone(),
            socket,
            held: Vec::new(),
            tick: 0,
            rng: 0x9e37_79b9_7f4a_7c15 ^ args.local_peer as u64,
            heard: [false; MAX_PEERS],
            lost_session: false,
            last_desyncs: 0,
            outgoing: Vec::new(),
            receive_buffer: vec![0; 64 * 1024],
            sent_bytes: 0,
            sent_messages: 0,
            received_messages: 0,
        })
    }

    // One tick: take in what's arrived, update the session with this window's player's input, send.
    pub fn tick(&mut self, input: Input) {
        self.tick += 1;

        self.receive();

        let mut peer_input = PeerInput::default();
        peer_input.inputs[0] = input;
        self.session.update(peer_input);

        self.session.drain_outgoing(&mut self.outgoing);
        let mut outgoing = std::mem::take(&mut self.outgoing);
        for (to, message) in outgoing.drain(..) {
            let mut bytes = Vec::new();
            message.encode(&mut bytes);
            self.send(to.0 as usize, bytes);
        }
        self.outgoing = outgoing;
        self.flush_held();

        self.log_changes();
    }

    fn receive(&mut self) {
        loop {
            match self.socket.recv_from(&mut self.receive_buffer) {
                Ok((len, from)) => {
                    let mut peer = None;
                    for p in 0..self.args.peers.len() {
                        if self.args.peers[p] == from && p != self.local_peer {
                            peer = Some(p);
                        }
                    }
                    let Some(peer) = peer else {
                        continue;
                    };
                    if let Some(message) = Message::decode(&self.receive_buffer[..len]) {
                        if message.from().0 as usize == peer {
                            self.received_messages += 1;
                            self.session.receive(&message);
                        }
                    }
                }
                Err(e) => {
                    match e.kind() {
                        std::io::ErrorKind::WouldBlock => break,
                        // Windows reports a send to a port nobody's listening on (a window not started yet) on
                        // the next receive. Nothing to do.
                        std::io::ErrorKind::ConnectionReset => continue,
                        _ => {
                            log_err(&format!("net: receive failed: {}", e));
                            break;
                        }
                    }
                }
            }
        }
    }

    fn next_unit(&mut self) -> f32 {
        // splitmix64
        self.rng = self.rng.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }

    fn send(&mut self, to: usize, bytes: Vec<u8>) {
        if self.args.loss > 0.0 && self.next_unit() < self.args.loss {
            return;
        }

        let mut delay_ms = self.args.delay_ms as f32;
        if self.args.jitter_ms > 0 {
            delay_ms += self.next_unit() * self.args.jitter_ms as f32;
        }
        let delay_ticks = (delay_ms / MS_PER_TICK).round() as u64;
        if delay_ticks == 0 {
            self.send_now(to, &bytes);
        }
        else {
            self.held.push((self.tick + delay_ticks, to, bytes));
        }
    }

    fn flush_held(&mut self) {
        let mut i = 0;
        while i < self.held.len() {
            if self.held[i].0 <= self.tick {
                let (_, to, bytes) = self.held.remove(i);
                self.send_now(to, &bytes);
            }
            else {
                i += 1;
            }
        }
    }

    fn send_now(&mut self, to: usize, bytes: &[u8]) {
        self.sent_messages += 1;
        self.sent_bytes += bytes.len() as u64;
        // A peer that isn't running yet just doesn't get it (resent until acknowledged).
        let _ = self.socket.send_to(bytes, self.args.peers[to]);
    }

    // Says on the console when peers are first heard from, the session's lost or desyncs, and every couple of
    // seconds how it's going.
    fn log_changes(&mut self) {
        for p in 0..self.args.peers.len() {
            if p != self.local_peer && !self.heard[p] && self.session.heard_from(PeerId(p as u8)) {
                self.heard[p] = true;
                log_info(&format!("net: connected to peer {} ({})", p, self.args.peers[p]));
            }
        }

        if self.session.is_removed() && !self.lost_session {
            self.lost_session = true;
            if self.local_peer == COORDINATOR.0 as usize {
                log_err("net: removed from the session");
            }
            else {
                log_err("net: lost the coordinator (peer 0): the session's over");
            }
        }

        if self.session.stats.desyncs > self.last_desyncs {
            self.last_desyncs = self.session.stats.desyncs;
            log_err(&format!("net: DESYNC with a peer: {:?}", self.session.stats.first_desync));
        }

        if self.tick % STATUS_INTERVAL == 0 {
            log_info(&self.status_line());
        }
    }

    // Whether a player is shown dead. Another window's player can be predicted dead (standing in a car's path,
    // before we know they hopped away) and brought back by a rollback, which looks like a death and a revival.
    // Unless instant_deaths, they're shown dead only once every input up to their death is in: a few frames late
    // (about one one-way trip), never wrong. This window's own players are shown as predicted.
    pub fn shown_alive_state(&self, player_id: PlayerId, predicted: AliveState, round_id: u8) -> AliveState {
        if self.args.instant_deaths || predicted != AliveState::Dead || player_id == self.local_player {
            return predicted;
        }
        if let Some(complete) = self.session.state_at(self.session.complete_frame()) {
            if complete.get_round_id() == round_id && complete.rules_state.fst.get_player_alive(player_id) == AliveState::Alive {
                return AliveState::Alive;
            }
        }
        predicted
    }

    // A short line for the top of the window (main.rs, F2).
    pub fn overlay_line(&self) -> String {
        let s = &self.session.stats;
        let mut line = format!("net peer {}", self.local_peer);
        if self.session.is_removed() {
            line.push_str(" | SESSION OVER");
        }
        for p in 0..self.args.peers.len() {
            if p == self.local_peer {
                continue;
            }
            if !self.heard[p] {
                line.push_str(&format!(" | waiting for peer {}", p));
                continue;
            }
            match self.session.rtt(PeerId(p as u8)) {
                Some(rtt) => line.push_str(&format!(" | p{} {:.0}ms", p, rtt * MS_PER_TICK)),
                None => line.push_str(&format!(" | p{} -", p)),
            }
        }
        let mean_rollback = if s.rollbacks > 0 { s.rolled_back_frames as f32 / s.rollbacks as f32 } else { 0.0 };
        line.push_str(&format!(" | rollbacks {} ({:.1}f) | stalls {}", s.rollbacks, mean_rollback, s.stalled));
        if s.desyncs > 0 {
            line.push_str(" | DESYNC");
        }
        line
    }

    pub fn status_line(&self) -> String {
        let s = &self.session.stats;
        let mut rtts = String::new();
        for p in 0..self.args.peers.len() {
            if p == self.local_peer {
                continue;
            }
            match self.session.rtt(PeerId(p as u8)) {
                Some(rtt) => rtts.push_str(&format!(" p{} {:.0}ms", p, rtt * MS_PER_TICK)),
                None => rtts.push_str(&format!(" p{} -", p)),
            }
        }
        let mean_rollback = if s.rollbacks > 0 { s.rolled_back_frames as f32 / s.rollbacks as f32 } else { 0.0 };
        format!(
            "net: peer {} frame {} confirmed {} | rtt{} | rollbacks {} (mean {:.1}, max {}) | stalled {} waited {} | sent {} msgs {:.0} B avg, received {}",
            self.local_peer, self.session.frame(), self.session.confirmed_frame(), rtts, s.rollbacks, mean_rollback,
            s.max_rollback, s.stalled, s.waited, self.sent_messages,
            if self.sent_messages > 0 { self.sent_bytes as f32 / self.sent_messages as f32 } else { 0.0 },
            self.received_messages)
    }
}
