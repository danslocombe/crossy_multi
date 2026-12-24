// A networked game: this window is one peer of a rollback session (crossy_rollback, docs/rollback.md), talking to the
// other windows over UDP. Dev only for now. Two ways in: a running game hosts, or joins one that does (net_host,
// net_join: docs/online-lobby-progress.md), or every window's launched with --net (launch_args.rs). Players join by
// pressing, from the lobby (or with --net-round straight into a round).
//
// What a machine of the game does with the session (its players' joins and presses, who's gone, which state to read for
// what) is crossy_rollback's NetPeer, which the rollback harness soaks. This adds the wire (net_wire.rs: a socket or the
// loopback, and fake network conditions), who's at which address, machines coming and going (net_control.rs), and the
// status lines. Each tick, Client::tick gives it this window's players' inputs (the usual devices and buffering, or a
// bot). Everything else reads the game through Game/Client::view and Client::committed. A rollback just changes what's
// shown next.
//
// With --net-loopback (and in functional tests) the other peers aren't windows: they're NetPeers in this process
// with bots playing, linked by queues instead of the socket (net_loopback.rs). Only the wire knows.

use std::net::{SocketAddr, UdpSocket};

use crossy_multi_core::crossy_ruleset::GameConfig;
use crossy_multi_core::{GameState, PlayerId, PlayerInputs};
use crossy_rollback::{NetPeer, PeerId, SessionConfig, COORDINATOR, MAX_PEERS, MESSAGE_VERSION};

use crate::net_control::{ControlMessage, ControlState, SessionProfile, TAG as CONTROL_TAG};
use crate::net_loopback::Loopback;
use crate::net_wire::{Link, Wire};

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

// The host's: who a slot's been given to, from when they ask until they've gone.
#[derive(Debug, Clone, Copy)]
struct HostJoin {
    endpoint: SocketAddr,
    // Which asking this answers, as the same one can arrive more than once.
    nonce: u32,
    incarnation: u32,
    // If they're not in the session by then, the slot's free again.
    expires: u64,
}

// How often the status line goes to the console (ticks).
const STATUS_INTERVAL: u64 = 120;

const MS_PER_TICK: f32 = 1000.0 / 60.0;

// What the screen says about the network (NetGame::screen_message, drawn by Client::draw): waiting, once the game's
// been held up this long waiting for a peer's inputs (a peer gone quiet is waited for until the disconnect timeout,
// 5s); and for this long after a peer's removed.
const WAITING_MESSAGE_AFTER_TICKS: u32 = 30;
const DISCONNECTED_MESSAGE_TICKS: u64 = 3 * 60;

// How long the host keeps a slot for a machine that asked and hasn't turned up, and how long a machine that asked waits
// to be in the game before giving up.
const HOST_JOIN_TIMEOUT_TICKS: u64 = 600;
const JOIN_HANDSHAKE_TIMEOUT_TICKS: u64 = 600;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NetMessage {
    // The game's held up waiting for a peer.
    Waiting,
    // A peer's gone (they left, or weren't heard from for the disconnect timeout): their players left.
    Disconnected,
}

pub struct NetGame {
    // The session and this window's players' joins (crossy_rollback's NetPeer).
    pub peer: NetPeer,
    pub local_peer: usize,
    pub args: NetArgs,

    // Runtime sessions (net_host, net_join): machines can join, and the host tells everyone who's where. In a --net one
    // the peers are args.peers from the start.
    runtime: bool,
    // Everyone else's address (never our own: we don't know what others see).
    endpoints: [Option<SocketAddr>; MAX_PEERS],
    control: ControlState,
    // The map's, for machines joining.
    seed: u32,
    // The host's: who each slot's been given to.
    joins: [Option<HostJoin>; MAX_PEERS],
    // The host's: gone before they were in (peer, incarnation), to remove once they are.
    leaving: Vec<(PeerId, u32)>,
    // How new `endpoints` is: the host counts up as it changes, a guest takes only newer ones.
    peer_table_revision: u32,
    // The host's said the game's over.
    closed: bool,

    pub wire: Wire,
    // The incarnation each slot's heard and logged_removed are about.
    logged_incarnation: [u32; MAX_PEERS],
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
    pub received_messages: u64,
}

// Network lines go to the in-game console (backtick; on screen with --debug) and the terminal that launched it.
pub fn log_info(line: &str) {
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
            Link::Loopback {
                loopback: Box::new(Loopback::new(args.local_peer, peer_count, &start_state, map_seed, &founders, disconnect_timeout)),
                addresses: args.peers.clone(),
            }
        }
        else {
            Link::Udp(Wire::bind(args.peers[args.local_peer])?)
        };

        let mut endpoints = [None; MAX_PEERS];
        for p in 0..peer_count {
            if p != args.local_peer {
                endpoints[p] = Some(args.peers[p]);
            }
        }
        let wire = Wire::new(link, args.local_peer as u64);
        Ok(Self::create(peer, args.clone(), wire, false, endpoints, ControlState::new(), map_seed))
    }

    // Hosts a game from this state on, listening on socket, with room for MAX_PEERS machines.
    pub fn start_host(socket: UdpSocket, state: GameState, seed: u32) -> Self {
        let config = SessionConfig::new(COORDINATOR, MAX_PEERS);
        let peer = NetPeer::new(config, state, seed, &[COORDINATOR]);
        let args = NetArgs { local_peer: 0, peers: Vec::new(), round: false, loopback: false };
        Self::create(peer, args, Wire::new(Link::Udp(socket), 0), true, [None; MAX_PEERS], ControlState::new(), seed)
    }

    fn create(peer: NetPeer, args: NetArgs, wire: Wire, runtime: bool, endpoints: [Option<SocketAddr>; MAX_PEERS], control: ControlState, seed: u32) -> Self {
        Self {
            local_peer: peer.local_peer().0 as usize,
            peer,
            args,
            runtime,
            endpoints,
            control,
            seed,
            joins: [None; MAX_PEERS],
            leaving: Vec::new(),
            peer_table_revision: 0,
            closed: false,
            wire,
            logged_incarnation: [0; MAX_PEERS],
            heard: [false; MAX_PEERS],
            logged_joined: false,
            logged_removed: [false; MAX_PEERS],
            lost_session: false,
            last_desyncs: 0,
            stalled_updates: 0,
            disconnected_until: 0,
            outgoing: Vec::new(),
            gone: Vec::new(),
            received_messages: 0,
        }
    }

    // The coordinator: the only one who lets machines in and out.
    fn is_host(&self) -> bool {
        self.local_peer == COORDINATOR.0 as usize
    }

    // Slots, taken or not.
    pub fn peer_count(&self) -> usize {
        self.peer.session.config.peer_count
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    // One tick: take in what's arrived, update the session with this window's players' inputs and joins (inputs:
    // the input controller's, by player id), send. Returns this window's players whose join was turned away (the
    // game was full) or who are gone (left, or drowned in the lobby): whatever drives them can stop.
    pub fn tick(&mut self, inputs: &PlayerInputs) -> &[PlayerId] {
        let mut arrived = Vec::new();
        self.wire.receive(&mut arrived);
        self.control.tick(&mut self.wire);
        for (from, bytes) in arrived {
            self.receive(from, bytes);
        }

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
            // Not there: they've left, or we haven't been told where they are yet.
            if let Some(endpoint) = self.endpoints[to.0 as usize] {
                self.wire.send(endpoint, bytes);
            }
        }
        self.outgoing = outgoing;

        self.maintain_host();
        self.wire.flush();
        self.log_changes();
        &self.gone
    }

    fn receive(&mut self, from: SocketAddr, bytes: Vec<u8>) {
        if bytes.first() == Some(&CONTROL_TAG) {
            if let Some(message) = self.control.receive(&mut self.wire, from, &bytes) {
                self.handle_control(from, message);
            }
            return;
        }
        for p in 0..self.peer_count() {
            if self.endpoints[p] == Some(from) {
                if self.peer.receive(PeerId(p as u8), &bytes) {
                    self.received_messages += 1;
                }
                break;
            }
        }
    }

    fn send_control(&mut self, to: SocketAddr, message: &ControlMessage) {
        self.control.send(&mut self.wire, to, message);
    }

    // The host's: the guests, and where they are. (Everyone knows where the host is: they asked it to join.)
    fn peer_list(&self) -> Vec<(u8, SocketAddr)> {
        let mut peers = Vec::new();
        for p in 0..self.peer_count() {
            if let Some(endpoint) = self.endpoints[p] {
                peers.push((p as u8, endpoint));
            }
        }
        peers
    }

    fn broadcast_peer_table(&mut self) {
        if !self.runtime {
            return;
        }
        self.peer_table_revision += 1;
        let peers = self.peer_list();
        let message = ControlMessage::PeerTable { revision: self.peer_table_revision, peers: peers.clone() };
        for (_, endpoint) in peers {
            self.send_control(endpoint, &message);
        }
    }

    fn handle_control(&mut self, from: SocketAddr, message: ControlMessage) {
        let from_host = !self.is_host() && self.endpoints[COORDINATOR.0 as usize] == Some(from);
        match message {
            ControlMessage::JoinRequest { protocol_version, nonce } => {
                if self.is_host() && self.runtime {
                    self.handle_join_request(from, protocol_version, nonce);
                }
            }
            ControlMessage::Leave { peer_id, incarnation } => {
                if self.is_host() {
                    self.handle_leave(from, PeerId(peer_id), incarnation);
                }
            }
            ControlMessage::PeerTable { revision, peers } => {
                if from_host && revision > self.peer_table_revision {
                    self.peer_table_revision = revision;
                    set_guest_endpoints(&mut self.endpoints, self.local_peer, &peers);
                }
            }
            ControlMessage::SessionClosed { reason } => {
                if from_host && !self.closed {
                    self.closed = true;
                    log_info(&format!("net: session closed: {}", reason));
                }
            }
            // A join's, and it's over.
            ControlMessage::JoinAccept { .. } | ControlMessage::JoinReject { .. } | ControlMessage::Ack { .. } => {}
        }
    }

    fn handle_join_request(&mut self, from: SocketAddr, protocol_version: u8, nonce: u32) {
        if protocol_version != MESSAGE_VERSION {
            self.send_control(from, &ControlMessage::JoinReject { nonce, reason: format!("protocol version {} != {}", protocol_version, MESSAGE_VERSION) });
            return;
        }

        // Asked already (the request was sent again, or came twice): the same answer.
        let mut slot = None;
        for p in 0..self.peer_count() {
            if let Some(join) = self.joins[p] {
                if join.endpoint == from && join.nonce == nonce {
                    slot = Some(p);
                }
            }
        }

        if slot.is_none() {
            for p in 1..self.peer_count() {
                let life = self.peer.session.lives()[p];
                let in_session = life.is_present() && !life.is_removed();
                if !in_session && !self.peer.session.is_adding(PeerId(p as u8)) && self.joins[p].is_none() {
                    slot = Some(p);
                    break;
                }
            }
            let Some(p) = slot else {
                self.send_control(from, &ControlMessage::JoinReject { nonce, reason: "the game's full".to_owned() });
                return;
            };
            self.joins[p] = Some(HostJoin {
                endpoint: from,
                nonce,
                incarnation: self.peer.session.next_incarnation(PeerId(p as u8)),
                expires: self.wire.now() + HOST_JOIN_TIMEOUT_TICKS,
            });
            self.endpoints[p] = Some(from);
            self.broadcast_peer_table();
        }

        if let Some(p) = slot {
            if let Some(join) = self.joins[p] {
                let accept = ControlMessage::JoinAccept {
                    nonce,
                    peer_id: p as u8,
                    incarnation: join.incarnation,
                    seed: self.seed,
                    profile: SessionProfile::from_config(&self.peer.session.config),
                    revision: self.peer_table_revision,
                    peers: self.peer_list(),
                };
                self.send_control(from, &accept);
            }
        }
    }

    // A machine says it's going: its players leave now, rather than everyone waiting to stop hearing from it.
    fn handle_leave(&mut self, from: SocketAddr, peer: PeerId, incarnation: u32) {
        let p = peer.0 as usize;
        if p >= self.peer_count() || p == self.local_peer || self.endpoints[p] != Some(from) {
            return;
        }
        self.leaving.push((peer, incarnation));
        self.free_slot(p);
        self.broadcast_peer_table();
    }

    // Nothing more to or from whoever had it. (The session might not have removed them yet: handle_join_request looks.)
    fn free_slot(&mut self, p: usize) {
        if let Some(endpoint) = self.endpoints[p] {
            self.control.forget_endpoint(endpoint);
        }
        self.endpoints[p] = None;
        self.joins[p] = None;
    }

    fn maintain_host(&mut self) {
        if !self.is_host() {
            return;
        }

        let mut i = 0;
        while i < self.leaving.len() {
            let (peer, incarnation) = self.leaving[i];
            let life = self.peer.session.lives()[peer.0 as usize];
            if life.is_present() && !life.is_removed() && life.incarnation == incarnation {
                self.peer.request_remove(peer);
                self.leaving.remove(i);
            }
            else if self.peer.session.is_adding(peer) {
                // They'd said hello: they have to be in before they can be out.
                i += 1;
            }
            else {
                self.leaving.remove(i);
            }
        }

        // Slots whose machine never turned up, or has been removed (not heard from).
        let mut changed = false;
        for p in 0..self.peer_count() {
            let Some(join) = self.joins[p] else {
                continue;
            };
            let life = self.peer.session.lives()[p];
            if life.is_present() && life.incarnation == join.incarnation {
                if life.is_removed() {
                    self.free_slot(p);
                    changed = true;
                }
            }
            else if self.wire.now() >= join.expires && !self.peer.session.is_adding(PeerId(p as u8)) {
                self.free_slot(p);
                changed = true;
            }
        }
        if changed {
            self.broadcast_peer_table();
        }
    }

    // Tells the others this window's going: the host that its game's over, a guest the host.
    fn send_leave(&mut self) {
        if self.closed || self.wire.is_loopback() || self.peer.session.is_removed() {
            return;
        }
        if self.is_host() {
            for (_, endpoint) in self.peer_list() {
                self.send_control(endpoint, &ControlMessage::SessionClosed { reason: "the host left".to_owned() });
            }
        }
        else if let Some(endpoint) = self.endpoints[COORDINATOR.0 as usize] {
            let incarnation = self.peer.session.config.local_incarnation;
            self.send_control(endpoint, &ControlMessage::Leave { peer_id: self.local_peer as u8, incarnation });
        }
    }

    // Says on the console when peers are first heard from, the session's lost or desyncs, and every couple of
    // seconds how it's going.
    fn log_changes(&mut self) {
        for p in 0..self.peer_count() {
            // Another machine has the slot now.
            let incarnation = self.peer.session.lives()[p].incarnation;
            if incarnation != self.logged_incarnation[p] {
                self.logged_incarnation[p] = incarnation;
                self.heard[p] = false;
                self.logged_removed[p] = false;
            }
        }
        for p in 0..self.peer_count() {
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
        for p in 0..self.peer_count() {
            if p != self.local_peer && !self.logged_removed[p] && self.peer.session.lives()[p].is_removed() {
                self.logged_removed[p] = true;
                self.disconnected_until = self.wire.now() + DISCONNECTED_MESSAGE_TICKS;
                log_info(&format!("net: peer {} is gone, its players left", p));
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

        if self.wire.now() % STATUS_INTERVAL == 0 {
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
        if self.wire.now() < self.disconnected_until {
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
        for p in 0..self.peer_count() {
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
        line.push_str(&self.wire.overlay_text());
        if s.desyncs > 0 {
            line.push_str(" | DESYNC");
        }
        line
    }

    pub fn status_line(&self) -> String {
        let s = &self.peer.session.stats;
        let mut rtts = String::new();
        for p in 0..self.peer_count() {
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
            s.max_rollback, s.stalled, s.waited, self.wire.sent_messages,
            if self.wire.sent_messages > 0 { self.wire.sent_bytes as f32 / self.wire.sent_messages as f32 } else { 0.0 },
            self.received_messages, self.wire.conditions_text())
    }
}

// Where the other guests are, as the host says. Not where the host is, which we know (it asked for nothing about itself:
// it doesn't know what we call it), nor us.
fn set_guest_endpoints(endpoints: &mut [Option<SocketAddr>; MAX_PEERS], local_peer: usize, peers: &[(u8, SocketAddr)]) {
    for p in 1..MAX_PEERS {
        endpoints[p] = None;
    }
    for (peer, endpoint) in peers.iter() {
        let p = *peer as usize;
        if p < MAX_PEERS && p != local_peer && p != COORDINATOR.0 as usize {
            endpoints[p] = Some(*endpoint);
        }
    }
}

enum PendingStage {
    // For the host to answer.
    Requesting,
    // For its welcome: we're a peer of its session, saying hello.
    Waiting { peer: NetPeer, seed: u32 },
}

// A join on its way: asks the host, then waits to be welcomed into its session. Client::tick drives it whatever's on
// screen, and plays the game (into_net) once it's joined.
pub struct PendingJoin {
    pub wire: Wire,
    host_addr: SocketAddr,
    control: ControlState,
    nonce: u32,
    stage: PendingStage,
    endpoints: [Option<SocketAddr>; MAX_PEERS],
    // The newest list of guests from the host, and its revision.
    guests: Vec<(u8, SocketAddr)>,
    revision: u32,
}

impl PendingJoin {
    pub fn new(socket: UdpSocket, host_addr: SocketAddr) -> Self {
        let mut wire = Wire::new(Link::Udp(socket), 0);
        let nonce = match wire.local_port() {
            Some(port) => port as u32,
            None => 1,
        };
        let mut endpoints = [None; MAX_PEERS];
        endpoints[COORDINATOR.0 as usize] = Some(host_addr);
        let mut control = ControlState::new();
        control.send(&mut wire, host_addr, &ControlMessage::JoinRequest { protocol_version: MESSAGE_VERSION, nonce });
        Self {
            wire,
            host_addr,
            control,
            nonce,
            stage: PendingStage::Requesting,
            endpoints,
            guests: Vec::new(),
            revision: 0,
        }
    }

    pub fn is_joined(&self) -> bool {
        match &self.stage {
            PendingStage::Requesting => false,
            PendingStage::Waiting { peer, .. } => peer.session.is_joined(),
        }
    }

    // An error if it's not going to happen.
    pub fn tick(&mut self) -> Result<(), String> {
        let mut arrived = Vec::new();
        self.wire.receive(&mut arrived);
        self.control.tick(&mut self.wire);

        for (from, bytes) in arrived {
            if bytes.first() == Some(&CONTROL_TAG) {
                if let Some(message) = self.control.receive(&mut self.wire, from, &bytes) {
                    if from == self.host_addr {
                        self.handle_control(message)?;
                    }
                }
                continue;
            }
            for p in 0..MAX_PEERS {
                if self.endpoints[p] == Some(from) {
                    if let PendingStage::Waiting { peer, .. } = &mut self.stage {
                        peer.receive(PeerId(p as u8), &bytes);
                    }
                }
            }
        }

        if let PendingStage::Waiting { peer, .. } = &mut self.stage {
            let mut gone = Vec::new();
            peer.update(&PlayerInputs::default(), &mut gone);
            let mut outgoing = Vec::new();
            peer.drain_outgoing(&mut outgoing);
            for (to, bytes) in outgoing {
                if let Some(endpoint) = self.endpoints[to.0 as usize] {
                    self.wire.send(endpoint, bytes);
                }
            }
        }
        self.wire.flush();

        if self.wire.now() >= JOIN_HANDSHAKE_TIMEOUT_TICKS && !self.is_joined() {
            return Err("the host didn't answer".to_owned());
        }
        Ok(())
    }

    fn handle_control(&mut self, message: ControlMessage) -> Result<(), String> {
        match message {
            ControlMessage::JoinAccept { nonce, peer_id, incarnation, seed, profile, revision, peers } => {
                if nonce != self.nonce || !matches!(self.stage, PendingStage::Requesting) {
                    return Ok(());
                }
                if peer_id == COORDINATOR.0 || peer_id >= profile.peer_count {
                    return Err("the host's answer made no sense".to_owned());
                }
                if revision >= self.revision {
                    self.revision = revision;
                    self.guests = peers;
                }
                set_guest_endpoints(&mut self.endpoints, peer_id as usize, &self.guests);
                log_info(&format!("net: join accepted as peer {} (incarnation {}, seed {})", peer_id, incarnation, seed));
                self.stage = PendingStage::Waiting { peer: NetPeer::join(profile.config(PeerId(peer_id), incarnation), seed), seed };
            }
            ControlMessage::JoinReject { nonce, reason } => {
                if nonce == self.nonce {
                    return Err(format!("join rejected: {}", reason));
                }
            }
            ControlMessage::PeerTable { revision, peers } => {
                if revision > self.revision {
                    self.revision = revision;
                    self.guests = peers;
                    // Until we know which of them we are, it's kept for then.
                    if let PendingStage::Waiting { peer, .. } = &self.stage {
                        set_guest_endpoints(&mut self.endpoints, peer.local_peer().0 as usize, &self.guests);
                    }
                }
            }
            ControlMessage::SessionClosed { reason } => {
                return Err(format!("session closed: {}", reason));
            }
            _ => {}
        }
        Ok(())
    }

    // The game, once it's joined.
    pub fn into_net(self) -> Result<NetGame, String> {
        match self.stage {
            PendingStage::Waiting { peer, seed } => {
                let args = NetArgs { local_peer: peer.local_peer().0 as usize, peers: Vec::new(), round: false, loopback: false };
                let mut net = NetGame::create(peer, args, self.wire, true, self.endpoints, self.control, seed);
                net.peer_table_revision = self.revision;
                Ok(net)
            }
            PendingStage::Requesting => Err("join not accepted".to_owned()),
        }
    }

    // Given up on. The host's told if it's let us in: it would wait for us.
    pub fn cancel(mut self) -> PendingClose {
        self.control.forget_endpoint(self.host_addr);
        if let PendingStage::Waiting { peer, .. } = &self.stage {
            let config = &peer.session.config;
            let leave = ControlMessage::Leave { peer_id: config.local_peer.0, incarnation: config.local_incarnation };
            self.control.send(&mut self.wire, self.host_addr, &leave);
        }
        PendingClose { wire: self.wire, control: self.control }
    }
}

// The wire kept a while after leaving, to say so again until it's answered (or it's been long enough:
// net_control's PENDING_TIMEOUT_TICKS).
pub struct PendingClose {
    wire: Wire,
    control: ControlState,
}

impl PendingClose {
    // Tells the others this window's leaving (or if it's the host, that the game's over).
    pub fn from_net(mut net: NetGame) -> Self {
        net.send_leave();
        Self { wire: net.wire, control: net.control }
    }

    // True when done.
    pub fn tick(&mut self) -> bool {
        let mut arrived = Vec::new();
        self.wire.receive(&mut arrived);
        for (from, bytes) in arrived {
            // The game's own messages are for a session that's over. Nor does anything control says matter now, but
            // whoever says it wants it acknowledged.
            if bytes.first() == Some(&CONTROL_TAG) {
                self.control.receive(&mut self.wire, from, &bytes);
            }
        }
        self.control.tick(&mut self.wire);
        self.wire.flush();
        !self.control.has_pending()
    }
}

#[cfg(test)]
mod tests;
