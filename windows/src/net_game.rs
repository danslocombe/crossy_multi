// A networked game: this window is one peer of a rollback session (crossy_rollback, docs/rollback.md), talking
// to the other windows over UDP. Dev only for now: launched with --net (see launch_args.rs), every window in the
// session from the start; players join by pressing, from the lobby (or with --net-round straight into a round).
//
// What a machine of the game does with the session (its players' joins and presses, who's gone, which state to
// read for what) is crossy_rollback's NetPeer, which the rollback harness soaks. This adds the socket (or the
// loopback), fake network conditions, and the status lines. Each tick, Client::tick gives it this window's players'
// inputs (the usual devices and buffering, or a bot). Everything else reads the game through Game/Client::view and
// Client::committed. A rollback just changes what's shown next.
//
// With --net-loopback (and in functional tests) the other peers aren't windows: they're NetPeers in this process
// with bots playing, linked by queues instead of the socket (net_loopback.rs). Only receive and send_now know.

use std::net::{SocketAddr, UdpSocket};

use crossy_multi_core::crossy_ruleset::GameConfig;
use crossy_multi_core::{GameState, PlayerId, PlayerInputs};
use crossy_rollback::{NetPeer, PeerId, SessionConfig, COORDINATOR, MAX_PEERS, MESSAGE_VERSION};

use crate::net_control::{self, ControlMessage, ControlState, SessionProfile, TAG as CONTROL_TAG};
use crate::net_loopback::Loopback;

#[derive(Debug, Clone)]
pub struct NetArgs {
    // This window's peer: an index into peers (0 is the coordinator).
    pub local_peer: usize,
    // Every peer's address, the same list in every window.
    pub peers: Vec<SocketAddr>,
    // Straight into a round once enough players have joined (the lobby bypassed), instead of the lobby. The same in
    // every window: it's in the start state.
    pub round: bool,
    // The other peers are bots in this process (net_loopback.rs), not other windows: peers only gives how many.
    pub loopback: bool,
}

struct HostJoin {
    endpoint : SocketAddr,
    nonce : u32,
    peer_id : usize,
    incarnation : u32,
    expires : u64,
}

// How often the status line goes to the console (ticks).
const STATUS_INTERVAL: u64 = 120;

const MS_PER_TICK: f32 = 1000.0 / 60.0;

// What the screen says about the network (NetGame::screen_message, drawn by Client::draw): waiting, once the game's
// been held up this long waiting for a peer's inputs (a peer gone quiet is waited for until the disconnect timeout,
// 5s); and for this long after a peer's removed.
const WAITING_MESSAGE_AFTER_TICKS: u32 = 30;
const DISCONNECTED_MESSAGE_TICKS: u64 = 3 * 60;
const HOST_JOIN_TIMEOUT_TICKS: u64 = 600;
const JOIN_HANDSHAKE_TIMEOUT_TICKS: u64 = 600;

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

    // Runtime sessions (net_host/net_join) have a dynamic peer table and control channel; the static --net path
    // fills endpoints from args.peers and starts no control traffic.
    runtime : bool,
    host : bool,
    peer_count : usize,
    endpoints : [Option<SocketAddr>; MAX_PEERS],
    control : ControlState,
    seed : u32,
    pending_joins : Vec<HostJoin>,
    peer_table_revision : u32,
    closed : bool,

    // Fake network conditions on this window's link, both ways: every message it sends or receives is held
    // delay_ms plus up to jitter_ms, or lost (loss is a chance, 0 to 1). Set in one window, they're the whole
    // link's: delay_ms is the one-way delay, the round trip twice it. Changed live by NetGame::set_lag.
    delay_ms: u32,
    jitter_ms: u32,
    loss: f32,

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

        let config = SessionConfig::new(PeerId(args.local_peer as u8), peer_count);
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

        let mut endpoints = [None; MAX_PEERS];
        for p in 0..peer_count {
            endpoints[p] = Some(args.peers[p]);
        }
        Ok(Self::create(peer, args.local_peer, args.clone(), link, false, false, peer_count, endpoints, ControlState::new(), map_seed))
    }

    // Promote a local game to a runtime host: capacity MAX_PEERS, listening on socket.
    pub fn start_host(socket: UdpSocket, advertised: SocketAddr, state: GameState, seed: u32) -> Self {
        let config = SessionConfig::new(PeerId(0), MAX_PEERS);
        let peer = NetPeer::new(config, state, seed, &[COORDINATOR]);
        let mut endpoints = [None; MAX_PEERS];
        endpoints[0] = Some(advertised);
        let args = NetArgs { local_peer : 0, peers : Vec::new(), round : false, loopback : false };
        Self::create(peer, 0, args, Link::Udp(socket), true, true, MAX_PEERS, endpoints, ControlState::new(), seed)
    }

    // A runtime guest whose Welcome has arrived and is now in the session.
    pub fn from_guest(socket: UdpSocket, peer: NetPeer, endpoints: [Option<SocketAddr>; MAX_PEERS], control: ControlState, profile: SessionProfile, seed: u32) -> Self {
        let local_peer = peer.session.config.local_peer.0 as usize;
        let args = NetArgs { local_peer, peers : Vec::new(), round : false, loopback : false };
        Self::create(peer, local_peer, args, Link::Udp(socket), true, false, profile.peer_count as usize, endpoints, control, seed)
    }

    #[allow(clippy::too_many_arguments)]
    fn create(peer: NetPeer, local_peer: usize, args: NetArgs, link: Link, runtime: bool, host: bool, peer_count: usize, endpoints: [Option<SocketAddr>; MAX_PEERS], control: ControlState, seed: u32) -> Self {
        Self {
            peer,
            local_peer,
            args,
            runtime,
            host,
            peer_count,
            endpoints,
            control,
            seed,
            pending_joins : Vec::new(),
            peer_table_revision : 0,
            closed : false,
            delay_ms: 0,
            jitter_ms: 0,
            loss: 0.0,
            link,
            held: Vec::new(),
            held_in: Vec::new(),
            outage_until: 0,
            tick: 0,
            rng: 0x9e37_79b9_7f4a_7c15 ^ local_peer as u64,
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
        }
    }

    pub fn peer_count(&self) -> usize {
        self.peer_count
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    // One tick: take in what's arrived, update the session with this window's players' inputs and joins (inputs:
    // the input controller's, by player id), send. Returns this window's players whose join was turned away (the
    // game was full) or who are gone (left, or drowned in the lobby): whatever drives them can stop.
    pub fn tick(&mut self, inputs: &PlayerInputs) -> &[PlayerId] {
        self.tick += 1;
        if let Link::Udp(socket) = &self.link {
            self.control.tick(socket, self.tick);
        }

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

        self.maintain_host();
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

        let mut datagrams : Vec<(SocketAddr, Vec<u8>)> = Vec::new();
        loop {
            let Link::Udp(socket) = &self.link else {
                break;
            };
            match socket.recv_from(&mut self.receive_buffer) {
                Ok((len, from)) => {
                    datagrams.push((from, self.receive_buffer[..len].to_vec()));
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
        for (from, bytes) in datagrams {
            self.handle_datagram(from, bytes);
        }
    }

    fn handle_datagram(&mut self, from: SocketAddr, bytes: Vec<u8>) {
        if bytes.first() == Some(&CONTROL_TAG) {
            let received = self.control.receive(from, &bytes);
            if let Some(ack) = received.ack {
                if let Link::Udp(socket) = &self.link {
                    net_control::send_ack(socket, from, ack);
                }
            }
            if let Some(message) = received.message {
                self.handle_control(from, message);
            }
            return;
        }
        let mut peer = None;
        for p in 0..self.peer_count {
            if p != self.local_peer && self.endpoints[p] == Some(from) {
                peer = Some(p);
                break;
            }
        }
        if let Some(peer) = peer {
            self.arrive(peer, bytes);
        }
    }

    // A message off the socket, through the fake conditions (outage, loss, delay) on its way in.
    fn arrive(&mut self, peer: usize, bytes: Vec<u8>) {
        if self.tick < self.outage_until {
            return;
        }
        if self.loss > 0.0 && self.next_unit() < self.loss {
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
        let mut delay_ms = self.delay_ms as f32;
        if self.jitter_ms > 0 {
            delay_ms += self.next_unit() * self.jitter_ms as f32;
        }
        (delay_ms / MS_PER_TICK).round() as u64
    }

    // The fake conditions on this window's link, both ways.
    pub fn set_lag(&mut self, delay_ms: u32, jitter_ms: u32, loss: f32) {
        self.delay_ms = delay_ms;
        self.jitter_ms = jitter_ms;
        self.loss = loss;
        log_info(&format!("net: {}", self.conditions_text()));
    }

    // The next of LAG_PRESETS_MS after the current delay (F3).
    pub fn next_lag_preset(&mut self) {
        let mut next = LAG_PRESETS_MS[0];
        for preset in LAG_PRESETS_MS {
            if preset > self.delay_ms {
                next = preset;
                break;
            }
        }
        self.set_lag(next, next / 4, self.loss);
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
        if self.delay_ms == 0 && self.jitter_ms == 0 && self.loss == 0.0 {
            return "no fake lag".to_owned();
        }
        format!("fake lag {}ms + up to {}ms jitter each way, {:.1}% loss", self.delay_ms, self.jitter_ms, self.loss * 100.0)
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
        if self.loss > 0.0 && self.next_unit() < self.loss {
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
                if let Some(endpoint) = self.endpoints[to] {
                    let _ = socket.send_to(bytes, endpoint);
                }
            }
            Link::Loopback(loopback) => loopback.send(to, bytes),
        }
    }

    fn send_control(&mut self, to: SocketAddr, message: &ControlMessage) {
        if let Link::Udp(socket) = &self.link {
            self.control.send(socket, to, message);
        }
    }

    fn peer_list(&self) -> Vec<(u8, SocketAddr)> {
        let mut peers = Vec::new();
        for p in 0..self.peer_count {
            if let Some(endpoint) = self.endpoints[p] {
                if p == self.local_peer && !self.host {
                    continue;
                }
                peers.push((p as u8, endpoint));
            }
        }
        peers
    }

    fn broadcast_peer_table(&mut self) {
        if !self.runtime || !self.host {
            return;
        }
        self.peer_table_revision = self.peer_table_revision.wrapping_add(1);
        let message = ControlMessage::PeerTable { revision : self.peer_table_revision, peers : self.peer_list() };
        let mut targets = Vec::new();
        for p in 0..self.peer_count {
            if p != self.local_peer {
                if let Some(endpoint) = self.endpoints[p] {
                    targets.push(endpoint);
                }
            }
        }
        for endpoint in targets {
            self.send_control(endpoint, &message);
        }
    }

    fn handle_control(&mut self, from: SocketAddr, message: ControlMessage) {
        match message {
            ControlMessage::JoinRequest { protocol_version, nonce } => {
                if !self.runtime || !self.host {
                    return;
                }
                if protocol_version != MESSAGE_VERSION {
                    self.send_control(from, &ControlMessage::JoinReject { nonce, reason : format!("protocol version {} != {}", protocol_version, MESSAGE_VERSION) });
                    return;
                }
                let mut assigned = None;
                for join in self.pending_joins.iter() {
                    if join.endpoint == from && join.nonce == nonce && join.expires > self.tick {
                        assigned = Some((join.peer_id, join.incarnation));
                        break;
                    }
                }
                if assigned.is_none() {
                    let mut chosen = None;
                    for p in 1..self.peer_count {
                        let mut pending = false;
                        for join in self.pending_joins.iter() {
                            if join.peer_id == p && join.expires > self.tick {
                                pending = true;
                            }
                        }
                        if pending {
                            continue;
                        }
                        let life = self.peer.session.lives()[p];
                        if life.is_present() && !life.is_removed() {
                            continue;
                        }
                        chosen = Some(p);
                        break;
                    }
                    let Some(p) = chosen else {
                        self.send_control(from, &ControlMessage::JoinReject { nonce, reason : "full".to_owned() });
                        return;
                    };
                    let incarnation = self.peer.session.next_incarnation(PeerId(p as u8));
                    if let Some(old_endpoint) = self.endpoints[p] {
                        if old_endpoint != from {
                            self.control.forget_endpoint(old_endpoint);
                        }
                    }
                    self.pending_joins.push(HostJoin {
                        endpoint : from,
                        nonce,
                        peer_id : p,
                        incarnation,
                        expires : self.tick + HOST_JOIN_TIMEOUT_TICKS,
                    });
                    self.endpoints[p] = Some(from);
                    assigned = Some((p, incarnation));
                    self.broadcast_peer_table();
                }
                let (p, incarnation) = assigned.unwrap();
                let profile = SessionProfile::from_config(&self.peer.session.config);
                let accept = ControlMessage::JoinAccept {
                    nonce,
                    peer_id : p as u8,
                    incarnation,
                    seed : self.seed,
                    profile,
                    peers : self.peer_list(),
                };
                self.send_control(from, &accept);
            }
            ControlMessage::JoinAccept { .. } | ControlMessage::JoinReject { .. } | ControlMessage::Ack { .. } => {}
            ControlMessage::PeerTable { revision, peers } => {
                if revision > self.peer_table_revision {
                    self.peer_table_revision = revision;
                    for (peer, endpoint) in peers {
                        let p = peer as usize;
                        if p < self.peer_count && p != self.local_peer {
                            self.endpoints[p] = Some(endpoint);
                        }
                    }
                }
            }
            ControlMessage::Leave { peer_id, incarnation } => {
                if !self.runtime || !self.host {
                    return;
                }
                let p = peer_id as usize;
                if p == 0 || p >= self.peer_count || self.endpoints[p] != Some(from) {
                    return;
                }
                let life = self.peer.session.lives()[p];
                if !life.is_present() || life.is_removed() || life.incarnation != incarnation {
                    return;
                }
                let _ = self.peer.request_remove(PeerId(peer_id));
                self.endpoints[p] = None;
                self.control.forget_endpoint(from);
                let mut i = 0;
                while i < self.pending_joins.len() {
                    if self.pending_joins[i].peer_id == p {
                        self.pending_joins.remove(i);
                    }
                    else {
                        i += 1;
                    }
                }
                self.broadcast_peer_table();
            }
            ControlMessage::SessionClosed { reason } => {
                if !self.host && !self.closed {
                    self.closed = true;
                    log_info(&format!("net: session closed: {}", reason));
                }
            }
        }
    }

    fn maintain_host(&mut self) {
        if !self.runtime || !self.host {
            return;
        }
        let tick = self.tick;
        let mut changed = false;
        let mut i = 0;
        while i < self.pending_joins.len() {
            if self.pending_joins[i].expires <= tick {
                let join = self.pending_joins.remove(i);
                let p = join.peer_id;
                let life = self.peer.session.lives()[p];
                if self.endpoints[p] == Some(join.endpoint) && (!life.is_present() || life.is_removed()) {
                    self.endpoints[p] = None;
                    changed = true;
                }
                self.control.forget_endpoint(join.endpoint);
            }
            else {
                i += 1;
            }
        }
        for p in 0..self.peer_count {
            if p == self.local_peer {
                continue;
            }
            if let Some(endpoint) = self.endpoints[p] {
                let life = self.peer.session.lives()[p];
                if life.is_present() && life.is_removed() {
                    let mut pending = false;
                    for join in self.pending_joins.iter() {
                        if join.peer_id == p && join.expires > tick {
                            pending = true;
                        }
                    }
                    if !pending {
                        self.endpoints[p] = None;
                        self.control.forget_endpoint(endpoint);
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.broadcast_peer_table();
        }
    }

    // Sends the transport notice when this window leaves or closes its session.
    pub fn send_leave(&mut self) {
        if self.runtime && !self.host {
            let incarnation = self.peer.session.config.local_incarnation;
            if let Some(endpoint) = self.endpoints[COORDINATOR.0 as usize] {
                self.send_control(endpoint, &ControlMessage::Leave { peer_id : self.local_peer as u8, incarnation });
            }
        }
        if self.runtime && self.host {
            let message = ControlMessage::SessionClosed { reason : "host left".to_owned() };
            let mut targets = Vec::new();
            for p in 0..self.peer_count {
                if p != self.local_peer {
                    if let Some(endpoint) = self.endpoints[p] {
                        targets.push(endpoint);
                    }
                }
            }
            for endpoint in targets {
                self.send_control(endpoint, &message);
            }
        }
    }

    // Says on the console when peers are first heard from, the session's lost or desyncs, and every couple of
    // seconds how it's going.
    fn log_changes(&mut self) {
        for p in 0..self.peer_count {
            if p != self.local_peer && !self.heard[p] && self.peer.session.heard_from(PeerId(p as u8)) {
                self.heard[p] = true;
                if self.args.loopback {
                    log_info(&format!("net: connected to peer {} (a bot in this process)", p));
                }
                else if let Some(endpoint) = self.endpoints[p] {
                    log_info(&format!("net: connected to peer {} ({})", p, endpoint));
                }
            }
        }

        if self.local_peer != COORDINATOR.0 as usize && !self.logged_joined && self.peer.session.is_joined() {
            self.logged_joined = true;
            log_info(&format!("net: joined the session at frame {}", self.peer.session.frame()));
        }
        for p in 0..self.peer_count {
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

    // Outcomes: the committed frame.
    pub fn committed(&self) -> &GameState {
        self.peer.committed()
    }

    // What's drawn moving: the predicted present, held at the committed frame across a round changeover.
    pub fn view(&self) -> &GameState {
        self.peer.view()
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
        for p in 0..self.peer_count {
            if p == self.local_peer {
                continue;
            }
            let life = self.peer.session.lives()[p];
            if !life.is_present() && self.endpoints[p].is_none() {
                continue;
            }
            if life.is_removed() {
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
        if self.delay_ms > 0 || self.jitter_ms > 0 || self.loss > 0.0 {
            line.push_str(&format!(" | lag {}+{}ms", self.delay_ms, self.jitter_ms));
            if self.loss > 0.0 {
                line.push_str(&format!(" {:.0}%", self.loss * 100.0));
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
        for p in 0..self.peer_count {
            if p == self.local_peer {
                continue;
            }
            let life = self.peer.session.lives()[p];
            if !life.is_present() && self.endpoints[p].is_none() {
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

enum PendingStage {
    Requesting,
    Waiting {
        peer : NetPeer,
        profile : SessionProfile,
        seed : u32,
        peer_id : usize,
    },
}

// A guest's async join handshake and Welcome wait. Driven by Client::tick even while title/paused; once
// Welcome has landed, Client installs the resulting NetGame.
pub struct PendingJoin {
    socket : UdpSocket,
    host_addr : SocketAddr,
    control : ControlState,
    nonce : u32,
    updates : u64,
    stage : PendingStage,
    endpoints : [Option<SocketAddr>; MAX_PEERS],
    revision : u32,
    joined : bool,
}

impl PendingJoin {
    pub fn new(socket: UdpSocket, host_addr: SocketAddr) -> Self {
        let nonce = match socket.local_addr() {
            Ok(addr) => addr.port() as u32,
            Err(_) => 1,
        };
        let mut pending = Self {
            socket,
            host_addr,
            control : ControlState::new(),
            nonce,
            updates : 0,
            stage : PendingStage::Requesting,
            endpoints : [None; MAX_PEERS],
            revision : 0,
            joined : false,
        };
        pending.endpoints[0] = Some(host_addr);
        pending.control.tick(&pending.socket, 0);
        let message = ControlMessage::JoinRequest { protocol_version : MESSAGE_VERSION, nonce };
        pending.control.send(&pending.socket, host_addr, &message);
        pending
    }

    pub fn is_joined(&self) -> bool {
        self.joined
    }

    pub fn tick(&mut self) -> Result<(), String> {
        self.updates += 1;
        self.control.tick(&self.socket, self.updates);

        let mut datagrams : Vec<(SocketAddr, Vec<u8>)> = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match self.socket.recv_from(&mut buf) {
                Ok((len, from)) => datagrams.push((from, buf[..len].to_vec())),
                Err(e) => {
                    match e.kind() {
                        std::io::ErrorKind::WouldBlock => break,
                        std::io::ErrorKind::ConnectionReset => continue,
                        _ => return Err(format!("receive failed: {}", e)),
                    }
                }
            }
        }

        let mut messages : Vec<(SocketAddr, ControlMessage)> = Vec::new();
        let mut rollback : Vec<(SocketAddr, Vec<u8>)> = Vec::new();
        for (from, bytes) in datagrams {
            if bytes.first() == Some(&CONTROL_TAG) {
                let received = self.control.receive(from, &bytes);
                if let Some(ack) = received.ack {
                    net_control::send_ack(&self.socket, from, ack);
                }
                if let Some(message) = received.message {
                    messages.push((from, message));
                }
            }
            else {
                rollback.push((from, bytes));
            }
        }

        for (from, message) in messages {
            match message {
                ControlMessage::JoinAccept { nonce, peer_id, incarnation, seed, profile, peers } => {
                    if nonce != self.nonce {
                        continue;
                    }
                    if let PendingStage::Requesting = self.stage {
                        if profile.peer_count as usize > MAX_PEERS || profile.peer_count == 0 || peer_id as usize >= profile.peer_count as usize {
                            return Err("join accepted with an invalid profile".to_owned());
                        }
                        for (p, endpoint) in peers {
                            let pi = p as usize;
                            if pi < MAX_PEERS {
                                self.endpoints[pi] = Some(endpoint);
                            }
                        }
                        self.endpoints[0] = Some(self.host_addr);
                        self.endpoints[peer_id as usize] = None;
                        let config = profile.config(PeerId(peer_id), incarnation);
                        let peer = NetPeer::join(config, seed);
                        log_info(&format!("net: join accepted as peer {} (incarnation {}, seed {})", peer_id, incarnation, seed));
                        self.stage = PendingStage::Waiting { peer, profile, seed, peer_id : peer_id as usize };
                    }
                    let _ = from;
                }
                ControlMessage::JoinReject { nonce, reason } => {
                    if nonce == self.nonce {
                        return Err(format!("join rejected: {}", reason));
                    }
                }
                ControlMessage::PeerTable { revision, peers } => {
                    if revision > self.revision {
                        self.revision = revision;
                        let local = match self.stage {
                            PendingStage::Waiting { peer_id, .. } => peer_id,
                            PendingStage::Requesting => MAX_PEERS,
                        };
                        for (p, endpoint) in peers {
                            let pi = p as usize;
                            if pi < MAX_PEERS && pi != local {
                                self.endpoints[pi] = Some(endpoint);
                            }
                        }
                    }
                }
                ControlMessage::SessionClosed { reason } => {
                    return Err(format!("session closed: {}", reason));
                }
                _ => {}
            }
        }

        if matches!(self.stage, PendingStage::Requesting) {
            if self.updates >= JOIN_HANDSHAKE_TIMEOUT_TICKS {
                return Err("join timed out".to_owned());
            }
            return Ok(());
        }

        for (from, bytes) in rollback {
            let local = match self.stage {
                PendingStage::Waiting { peer_id, .. } => peer_id,
                PendingStage::Requesting => continue,
            };
            let mut peer_index = None;
            for p in 0..MAX_PEERS {
                if p != local && self.endpoints[p] == Some(from) {
                    peer_index = Some(p);
                }
            }
            if let Some(p) = peer_index {
                if let PendingStage::Waiting { peer, .. } = &mut self.stage {
                    let _ = peer.receive(PeerId(p as u8), &bytes);
                }
            }
        }

        let mut outgoing = Vec::new();
        if let PendingStage::Waiting { peer, .. } = &mut self.stage {
            let mut gone = Vec::new();
            peer.update(&PlayerInputs::default(), &mut gone);
            peer.drain_outgoing(&mut outgoing);
            if peer.session.is_joined() {
                self.joined = true;
            }
        }
        for (to, bytes) in outgoing {
            let endpoint = self.endpoints[to.0 as usize].unwrap_or(self.host_addr);
            let _ = self.socket.send_to(&bytes, endpoint);
        }

        if self.updates >= JOIN_HANDSHAKE_TIMEOUT_TICKS {
            return Err("join timed out".to_owned());
        }
        Ok(())
    }

    pub fn into_net(self) -> Result<NetGame, String> {
        match self.stage {
            PendingStage::Waiting { peer, profile, seed, .. } => {
                Ok(NetGame::from_guest(self.socket, peer, self.endpoints, self.control, profile, seed))
            }
            PendingStage::Requesting => Err("join not accepted".to_owned()),
        }
    }
}

// Keeps the transport alive briefly after leaving, to resend Leave/SessionClosed until acked or timed out
// (net_control's PENDING_TIMEOUT_TICKS after it was sent).
pub struct PendingClose {
    socket : UdpSocket,
    control : ControlState,
    // Goes on from the game's: what's pending is timed by it.
    tick : u64,
}

impl PendingClose {
    // Tells the others this window's leaving (or if it's the host, that the game's over), unless the host already said
    // it is.
    pub fn from_net(mut net : NetGame) -> Option<Self> {
        if !net.is_closed() {
            net.send_leave();
        }
        match net.link {
            Link::Udp(socket) => Some(Self { socket, control : net.control, tick : net.tick }),
            Link::Loopback(_) => None,
        }
    }

    // True when done: everyone's acknowledged it, or it timed out.
    pub fn tick(&mut self) -> bool {
        self.tick += 1;

        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            match self.socket.recv_from(&mut buffer) {
                Ok((len, from)) => {
                    // The game's own messages are for a session that's over: only acknowledgements matter.
                    if buffer[..len].first() == Some(&CONTROL_TAG) {
                        let received = self.control.receive(from, &buffer[..len]);
                        if let Some(ack) = received.ack {
                            net_control::send_ack(&self.socket, from, ack);
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => continue,
                Err(_) => break,
            }
        }

        self.control.tick(&self.socket, self.tick);
        !self.control.has_pending()
    }
}

#[cfg(test)]
mod tests;
