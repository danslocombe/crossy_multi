// A networked game: this window is one peer of a rollback session (crossy_rollback, docs/rollback.md), talking
// to the other windows over UDP. Dev only for now: launched with --net (see launch_args.rs), every window in the
// session from the start; players join by pressing, from the lobby (or with --net-round straight into a round).
//
// What a machine of the game does with the session (its players' joins and presses, who's gone, which state to
// read for what) is crossy_rollback's NetPeer, which the rollback harness soaks. This adds the socket (or the
// loopback), fake network conditions, the presentation choice of showing outcomes as predicted, and the status
// lines. Each tick, Client::tick gives it this window's players' inputs (the usual devices and buffering, or a
// bot) and mirrors the session's present into the client's own timeline (for input and bots). Everything else
// reads the game through Client::view and Client::committed (view and committed below). A rollback just changes
// what's shown next.
//
// With --net-loopback (and in functional tests) the other peers aren't windows: they're NetPeers in this process
// with bots playing, linked by queues instead of the socket (net_loopback.rs). Only receive and send_now know.

use std::net::{SocketAddr, UdpSocket};

use crossy_multi_core::crossy_ruleset::GameConfig;
use crossy_multi_core::{GameState, PlayerId, PlayerInputs};
use crossy_rollback::{NetPeer, PeerId, SessionConfig, Timeline, COORDINATOR, MAX_PEERS};

use crate::input::InputDevice;
use crate::net_loopback::Loopback;

#[derive(Debug, Clone)]
pub struct NetArgs {
    // This window's peer: an index into peers (0 is the coordinator).
    pub local_peer: usize,
    // Every peer's address, the same list in every window.
    pub peers: Vec<SocketAddr>,
    // Fake network conditions on this window's link, both ways: every message it sends or receives is held
    // delay_ms plus up to jitter_ms, or lost (loss is a chance, 0 to 1). Set in one window, they're the whole
    // link's: delay_ms is the one-way delay, the round trip twice it. Changed live by NetGame::set_lag.
    pub delay_ms: u32,
    pub jitter_ms: u32,
    pub loss: f32,
    // A bot joins at the start.
    pub bot: bool,
    // Straight into a round once enough players have joined (the lobby bypassed), instead of the lobby. The same in
    // every window: it's in the start state.
    pub round: bool,
    // Show outcomes (who's alive, round ends, winners) as predicted instead of once they're committed (NetGame::committed).
    pub predicted_outcomes: bool,
    // How players' hops are drawn (hop_drawing.rs): other windows' late ones smoothed, as they are, or constant
    // length hops for everyone.
    pub hops: crate::hop_drawing::HopDrawing,
    // This window's presses apply this many frames later (SessionConfig::input_delay): its own hops lag a little,
    // everyone else's arrive that much less late.
    pub input_delay: u32,
    // Only this device joins in this window (None: any).
    pub device: Option<InputDevice>,
    // The other peers are bots in this process (net_loopback.rs), not other windows: peers only gives how many.
    pub loopback: bool,
}

// How often the status line goes to the console (ticks).
const STATUS_INTERVAL: u64 = 120;

const MS_PER_TICK: f32 = 1000.0 / 60.0;

// What the screen says about the network (NetGame::screen_message, drawn by Client::draw): waiting, once the game's
// been held up this long waiting for a peer's inputs (a peer gone quiet is waited for until the disconnect timeout,
// 5s); and for this long after a peer's removed.
const WAITING_MESSAGE_AFTER_TICKS: u32 = 30;
const DISCONNECTED_MESSAGE_TICKS: u64 = 3 * 60;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NetMessage {
    // The game's held up waiting for a peer.
    Waiting,
    // A peer's gone (not heard from for the disconnect timeout): their players left.
    Disconnected,
}

// F3 steps through these one-way delays (jitter a quarter of the delay).
const LAG_PRESETS_MS: [u32; 5] = [0, 30, 60, 100, 150];

pub struct NetGame {
    // The session and this window's players' joins (crossy_rollback's NetPeer).
    pub peer: NetPeer,
    pub local_peer: usize,
    pub args: NetArgs,

    link: Link,
    // Messages held back to fake a slower network: going out (send on tick, to peer, bytes) and coming in
    // (deliver on tick, from peer, bytes). Until outage_until, everything both ways is lost.
    held: Vec<(u64, usize, Vec<u8>)>,
    held_in: Vec<(u64, usize, Vec<u8>)>,
    outage_until: u64,
    tick: u64,
    rng: u64,
    heard: [bool; MAX_PEERS],
    // Said on the console: this window's in the session (a joiner, welcomed), and which peers have been removed.
    logged_joined: bool,
    logged_removed: [bool; MAX_PEERS],
    lost_session: bool,
    last_desyncs: u32,
    // Updates in a row that didn't advance the game: it's waiting for a peer's inputs (screen_message).
    stalled_updates: u32,
    // Until this tick, the screen says a peer's gone (screen_message).
    disconnected_until: u64,

    outgoing: Vec<(PeerId, Vec<u8>)>,
    gone: Vec<PlayerId>,
    receive_buffer: Vec<u8>,
    pub sent_bytes: u64,
    pub sent_messages: u64,
    pub received_messages: u64,
}

// How messages get to the other peers: a UDP socket, or queues to peers in this process.
enum Link {
    Udp(UdpSocket),
    Loopback(Box<Loopback>),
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
    // Every window builds the same start state: the lobby with nobody in it (players join by pressing), or with
    // `round`, the lobby bypassed: the round's countdown starts once enough have joined.
    pub fn start_state(round: bool) -> GameState {
        let mut config = GameConfig::default();
        config.bypass_lobby = round;
        GameState::new(config)
    }

    // A player driven from this window.
    pub fn is_local(&self, player: PlayerId) -> bool {
        self.peer.is_local(player)
    }

    pub fn start(args: &NetArgs, map_seed: u32) -> Result<Self, String> {
        let peer_count = args.peers.len();
        if peer_count < 2 || peer_count > MAX_PEERS {
            return Err(format!("--net-peers needs 2 to {} addresses, got {}", MAX_PEERS, peer_count));
        }
        if args.local_peer >= peer_count {
            return Err(format!("--net {} isn't one of the {} peers", args.local_peer, peer_count));
        }

        // Peer 0 (the coordinator) starts the session; every other window joins it (hello, welcome), as machines will
        // join a Steam lobby. Windows can start in any order: a joiner says hello until the coordinator answers, and
        // isn't in the session (so can't time out) until then.
        let founders = [COORDINATOR];
        let start_state = Self::start_state(args.round);

        let mut config = SessionConfig::new(PeerId(args.local_peer as u8), peer_count);
        config.input_delay = args.input_delay;
        let disconnect_timeout = config.disconnect_timeout;
        let peer = if args.local_peer == COORDINATOR.0 as usize {
            NetPeer::new(config, start_state.clone(), map_seed, &founders)
        }
        else {
            NetPeer::join(config, map_seed)
        };

        let link = if args.loopback {
            Link::Loopback(Box::new(Loopback::new(args.local_peer, peer_count, &start_state, map_seed, &founders, disconnect_timeout)))
        }
        else {
            let socket = match UdpSocket::bind(args.peers[args.local_peer]) {
                Ok(socket) => socket,
                Err(e) => return Err(format!("couldn't listen on {}: {}", args.peers[args.local_peer], e)),
            };
            if let Err(e) = socket.set_nonblocking(true) {
                return Err(format!("couldn't make the socket non-blocking: {}", e));
            }
            Link::Udp(socket)
        };

        Ok(Self {
            peer,
            local_peer: args.local_peer,
            args: args.clone(),
            link,
            held: Vec::new(),
            held_in: Vec::new(),
            outage_until: 0,
            tick: 0,
            rng: 0x9e37_79b9_7f4a_7c15 ^ args.local_peer as u64,
            heard: [false; MAX_PEERS],
            logged_joined: false,
            logged_removed: [false; MAX_PEERS],
            lost_session: false,
            last_desyncs: 0,
            stalled_updates: 0,
            disconnected_until: 0,
            outgoing: Vec::new(),
            gone: Vec::new(),
            receive_buffer: vec![0; 64 * 1024],
            sent_bytes: 0,
            sent_messages: 0,
            received_messages: 0,
        })
    }

    // One tick: take in what's arrived, update the session with this window's players' inputs and joins (inputs:
    // the input controller's, by player id), send. Returns this window's players whose join was turned away (the
    // game was full) or who are gone (left, or drowned in the lobby): whatever drives them can stop.
    pub fn tick(&mut self, inputs: &PlayerInputs) -> &[PlayerId] {
        self.tick += 1;

        self.receive();
        self.deliver_held_in();

        let result = self.peer.update(inputs, &mut self.gone);
        if result.advanced {
            self.stalled_updates = 0;
        }
        else {
            self.stalled_updates += 1;
        }

        self.peer.drain_outgoing(&mut self.outgoing);
        let mut outgoing = std::mem::take(&mut self.outgoing);
        for (to, bytes) in outgoing.drain(..) {
            self.send(to.0 as usize, bytes);
        }
        self.outgoing = outgoing;
        self.flush_held();

        // The peers in this process update straight after this one, each tick.
        if let Link::Loopback(loopback) = &mut self.link {
            loopback.tick();
        }

        self.log_changes();
        &self.gone
    }

    fn receive(&mut self) {
        if let Link::Loopback(loopback) = &mut self.link {
            let mut arrived = Vec::new();
            loopback.take_arrived(&mut arrived);
            for (peer, bytes) in arrived {
                self.arrive(peer, bytes);
            }
            return;
        }

        loop {
            let Link::Udp(socket) = &self.link else {
                return;
            };
            match socket.recv_from(&mut self.receive_buffer) {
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
                    let bytes = self.receive_buffer[..len].to_vec();
                    self.arrive(peer, bytes);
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

    // A message off the socket, through the fake conditions (outage, loss, delay) on its way in.
    fn arrive(&mut self, peer: usize, bytes: Vec<u8>) {
        if self.tick < self.outage_until {
            return;
        }
        if self.args.loss > 0.0 && self.next_unit() < self.args.loss {
            return;
        }
        let delay_ticks = self.fake_delay_ticks();
        if delay_ticks == 0 {
            self.deliver(peer, &bytes);
        }
        else {
            self.held_in.push((self.tick + delay_ticks, peer, bytes));
        }
    }

    fn deliver_held_in(&mut self) {
        let mut i = 0;
        while i < self.held_in.len() {
            if self.held_in[i].0 <= self.tick {
                let (_, peer, bytes) = self.held_in.remove(i);
                self.deliver(peer, &bytes);
            }
            else {
                i += 1;
            }
        }
    }

    fn deliver(&mut self, peer: usize, bytes: &[u8]) {
        if self.peer.receive(PeerId(peer as u8), bytes) {
            self.received_messages += 1;
        }
    }

    fn fake_delay_ticks(&mut self) -> u64 {
        let mut delay_ms = self.args.delay_ms as f32;
        if self.args.jitter_ms > 0 {
            delay_ms += self.next_unit() * self.args.jitter_ms as f32;
        }
        (delay_ms / MS_PER_TICK).round() as u64
    }

    // The fake conditions on this window's link, both ways (NetArgs::delay_ms).
    pub fn set_lag(&mut self, delay_ms: u32, jitter_ms: u32, loss: f32) {
        self.args.delay_ms = delay_ms;
        self.args.jitter_ms = jitter_ms;
        self.args.loss = loss;
        log_info(&format!("net: {}", self.conditions_text()));
    }

    // The next of LAG_PRESETS_MS after the current delay (F3).
    pub fn next_lag_preset(&mut self) {
        let mut next = LAG_PRESETS_MS[0];
        for preset in LAG_PRESETS_MS {
            if preset > self.args.delay_ms {
                next = preset;
                break;
            }
        }
        self.set_lag(next, next / 4, self.args.loss);
    }

    // Everything lost both ways for a while: what a dropped connection looks like (past the disconnect timeout, the
    // session's over).
    pub fn outage(&mut self, seconds: f32) {
        self.outage_until = self.tick + (seconds * 60.0) as u64;
        log_info(&format!("net: outage for {}s", seconds));
    }

    // With the loopback, one of its peers stops dead after this long (net_stop).
    pub fn stop_loopback_peer(&mut self, peer: usize, seconds: f32) -> Result<(), String> {
        let Link::Loopback(loopback) = &mut self.link else {
            return Err("only the loopback's peers (--net-loopback, networked scenes) can be stopped".to_owned());
        };
        if loopback.stop(peer, (seconds * 60.0) as u64) {
            Ok(())
        }
        else {
            Err(format!("no peer {} in this process", peer))
        }
    }

    pub fn conditions_text(&self) -> String {
        if self.args.delay_ms == 0 && self.args.jitter_ms == 0 && self.args.loss == 0.0 {
            return "no fake lag".to_owned();
        }
        format!("fake lag {}ms + up to {}ms jitter each way, {:.1}% loss", self.args.delay_ms, self.args.jitter_ms, self.args.loss * 100.0)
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
        if self.tick < self.outage_until {
            return;
        }
        if self.args.loss > 0.0 && self.next_unit() < self.args.loss {
            return;
        }

        let delay_ticks = self.fake_delay_ticks();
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
        match &mut self.link {
            // A peer that isn't running yet just doesn't get it (resent until acknowledged).
            Link::Udp(socket) => {
                let _ = socket.send_to(bytes, self.args.peers[to]);
            }
            Link::Loopback(loopback) => loopback.send(to, bytes),
        }
    }

    // Says on the console when peers are first heard from, the session's lost or desyncs, and every couple of
    // seconds how it's going.
    fn log_changes(&mut self) {
        for p in 0..self.args.peers.len() {
            if p != self.local_peer && !self.heard[p] && self.peer.session.heard_from(PeerId(p as u8)) {
                self.heard[p] = true;
                if self.args.loopback {
                    log_info(&format!("net: connected to peer {} (a bot in this process)", p));
                }
                else {
                    log_info(&format!("net: connected to peer {} ({})", p, self.args.peers[p]));
                }
            }
        }

        if self.local_peer != COORDINATOR.0 as usize && !self.logged_joined && self.peer.session.is_joined() {
            self.logged_joined = true;
            log_info(&format!("net: joined the session at frame {}", self.peer.session.frame()));
        }
        for p in 0..self.args.peers.len() {
            if p != self.local_peer && !self.logged_removed[p] && self.peer.session.lives()[p].is_removed() {
                self.logged_removed[p] = true;
                self.disconnected_until = self.tick + DISCONNECTED_MESSAGE_TICKS;
                log_info(&format!("net: peer {} is gone (not heard from for {}s), its players left", p, self.peer.session.config.disconnect_timeout / 60));
            }
        }

        if self.peer.session.is_removed() && !self.lost_session {
            self.lost_session = true;
            if self.local_peer == COORDINATOR.0 as usize {
                log_err("net: removed from the session");
            }
            else {
                log_err("net: lost the coordinator (peer 0): the session's over");
            }
        }

        if self.peer.session.stats.desyncs > self.last_desyncs {
            self.last_desyncs = self.peer.session.stats.desyncs;
            log_err(&format!("net: DESYNC with a peer: {:?}", self.peer.session.stats.first_desync));
        }

        if self.tick % STATUS_INTERVAL == 0 {
            log_info(&self.status_line());
        }
    }

    // Outcomes (NetPeer::committed): the committed frame, or with predicted_outcomes (net_outcomes predicted) the
    // predicted present, to compare (bots at 50ms: 2-3 round ends a minute flash up and go, the harness's "round
    // ends undone").
    pub fn committed(&self) -> &GameState {
        if self.args.predicted_outcomes {
            return self.peer.predicted();
        }
        self.peer.committed()
    }

    // What's drawn moving (NetPeer::view): the predicted present but across a round changeover. With predicted
    // outcomes, always the predicted present.
    pub fn view(&self) -> &GameState {
        if self.args.predicted_outcomes {
            return self.peer.predicted();
        }
        self.peer.view()
    }

    // Keeps the client's timeline at the predicted present, for what reads it as it would a local game's (input
    // and bots, which act on the present, and the map, which it generates ahead).
    pub fn mirror(&self, timeline: &mut Timeline) {
        timeline.show_state(self.peer.predicted());
    }

    // What to say on screen, if anything: waiting while the game's held up, else that a peer's gone for a while after.
    pub fn screen_message(&self) -> Option<NetMessage> {
        if self.peer.session.is_removed() {
            return None;
        }
        if self.stalled_updates >= WAITING_MESSAGE_AFTER_TICKS {
            return Some(NetMessage::Waiting);
        }
        if self.tick < self.disconnected_until {
            return Some(NetMessage::Disconnected);
        }
        None
    }

    // A short line for the top of the window (main.rs, F2).
    pub fn overlay_line(&self) -> String {
        let s = &self.peer.session.stats;
        let mut line = format!("net peer {}", self.local_peer);
        if self.peer.session.is_removed() {
            line.push_str(" | SESSION OVER");
        }
        else if !self.peer.session.is_joined() {
            line.push_str(" | joining (hello to peer 0)");
        }
        for p in 0..self.args.peers.len() {
            if p == self.local_peer {
                continue;
            }
            if self.peer.session.lives()[p].is_removed() {
                line.push_str(&format!(" | p{} gone", p));
                continue;
            }
            if !self.heard[p] {
                line.push_str(&format!(" | waiting for peer {}", p));
                continue;
            }
            match self.peer.session.rtt(PeerId(p as u8)) {
                Some(rtt) => line.push_str(&format!(" | p{} {:.0}ms", p, rtt * MS_PER_TICK)),
                None => line.push_str(&format!(" | p{} -", p)),
            }
        }
        let mean_rollback = if s.rollbacks > 0 { s.rolled_back_frames as f32 / s.rollbacks as f32 } else { 0.0 };
        line.push_str(&format!(" | rollbacks {} ({:.1}f) | stalls {}", s.rollbacks, mean_rollback, s.stalled));
        if self.args.delay_ms > 0 || self.args.jitter_ms > 0 || self.args.loss > 0.0 {
            line.push_str(&format!(" | lag {}+{}ms", self.args.delay_ms, self.args.jitter_ms));
            if self.args.loss > 0.0 {
                line.push_str(&format!(" {:.0}%", self.args.loss * 100.0));
            }
        }
        if self.tick < self.outage_until {
            line.push_str(&format!(" | OUTAGE {:.1}s", (self.outage_until - self.tick) as f32 / 60.0));
        }
        if s.desyncs > 0 {
            line.push_str(" | DESYNC");
        }
        line
    }

    pub fn status_line(&self) -> String {
        let s = &self.peer.session.stats;
        let mut rtts = String::new();
        for p in 0..self.args.peers.len() {
            if p == self.local_peer {
                continue;
            }
            match self.peer.session.rtt(PeerId(p as u8)) {
                Some(rtt) => rtts.push_str(&format!(" p{} {:.0}ms", p, rtt * MS_PER_TICK)),
                None => rtts.push_str(&format!(" p{} -", p)),
            }
        }
        let mean_rollback = if s.rollbacks > 0 { s.rolled_back_frames as f32 / s.rollbacks as f32 } else { 0.0 };
        format!(
            "net: peer {} frame {} confirmed {} | rtt{} | rollbacks {} (mean {:.1}, max {}) | stalled {} waited {} | sent {} msgs {:.0} B avg, received {} | {}",
            self.local_peer, self.peer.session.frame(), self.peer.session.confirmed_frame(), rtts, s.rollbacks, mean_rollback,
            s.max_rollback, s.stalled, s.waited, self.sent_messages,
            if self.sent_messages > 0 { self.sent_bytes as f32 / self.sent_messages as f32 } else { 0.0 },
            self.received_messages, self.conditions_text())
    }
}
