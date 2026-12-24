use crossy_multi_core::crossy_ruleset::GameConfig;
use crossy_multi_core::map::Map;
use crossy_multi_core::events::Event;
use crossy_multi_core::{GameState, Input, PlayerInputs};
use crate::checksum::{checksum, decode_state, encode_state};
use crate::input::{frame_player_inputs, life_at, PeerId, PeerInput, PeerLife, RosterEvent, COORDINATOR, MAX_LOCAL_PLAYERS, MAX_PEERS, NEVER};
use crate::message::{Inputs, Message, Welcome};
use crate::timeline::Timeline;

// Frames of inputs kept, indexed by frame % INPUT_RING: from the oldest frame not confirmed or not acknowledged to
// the newest received, which stays within history plus a little.
const INPUT_RING : usize = 512;

// Our checksums of confirmed frames, indexed by frame % CHECKSUM_RING, to compare with the ones peers send.
const CHECKSUM_RING : usize = 64;

// Time sync: every SYNC_INTERVAL updates, a session that's ahead of a peer by more than the peer is ahead of it waits
// half the difference (at most MAX_WAIT_FRAMES), so both see about as many rollbacks. AHEAD_SMOOTHING is how quickly
// the estimates follow new samples.
const SYNC_INTERVAL : u32 = 60;
const AHEAD_SMOOTHING : f32 = 0.1;
const MAX_WAIT_FRAMES : u32 = 8;

// A roster change happens this many frames more than max_prediction after the frame it's announced in: time for a
// joining machine's welcome to arrive and for it to catch up before anyone needs its inputs.
const ROSTER_LEAD_FRAMES : u32 = 30;

// Updates between a joining machine's hellos, and between the coordinator's resends of a welcome.
const RESEND_INTERVAL : u32 = 15;

// The most frames a session that's behind every other peer simulates in one update to catch up (a joining machine).
const MAX_CATCH_UP : u32 = 30;

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub local_peer : PeerId,
    // The local peer's incarnation for its current life in the session.
    pub local_incarnation : u32,
    // How many machines might be in the session (peer ids 0 to peer_count - 1). The same on every peer.
    pub peer_count : usize,
    // The furthest the session simulates past the last frame it has every input for. Past it, it stalls.
    pub max_prediction : u32,
    // Local inputs apply this many frames after they're given: fewer and shorter rollbacks, for some lag.
    pub input_delay : u32,
    // Confirmed frames that are a multiple of this are checksummed (1 to check every frame).
    pub checksum_interval : u32,
    // Whether to wait now and then when ahead of the other peers. See SYNC_INTERVAL.
    pub time_sync : bool,
    // Tests and the rollback harness only: keep what's confirmed for drain_confirmed_for_tests (each checksummed
    // frame's checksum) and drain_confirmed_inputs_for_tests (every frame's inputs), to check against a reference
    // run. Off in the game (nothing's kept, so a session nobody drains doesn't grow).
    pub record_for_tests : bool,
    // Frames the timeline keeps: confirmation (which waits for the coordinator to hear that every peer has every
    // input) can trail the current frame by this much before the session stalls. More than max_prediction.
    pub history : u32,
    // The coordinator removes a peer it hasn't heard from for this many updates.
    pub disconnect_timeout : u32,
}

impl SessionConfig {
    pub fn new(local_peer : PeerId, peer_count : usize) -> Self {
        Self {
            local_peer,
            local_incarnation : 0,
            peer_count,
            max_prediction : 8,
            input_delay : 0,
            checksum_interval : 16,
            time_sync : true,
            record_for_tests : false,
            history : 72,
            // The game's: 5 seconds without hearing from a machine and it's gone (the others stall meanwhile).
            disconnect_timeout : 5 * 60,
        }
    }
}

// Our state at a confirmed frame and a peer's differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Desync {
    pub peer : PeerId,
    pub frame : u32,
    pub ours : u64,
    pub theirs : u64,
}

#[derive(Debug, Clone, Default)]
pub struct SessionStats {
    pub updates : u32,
    // Frames simulated forward (not counting replays), and how many of those were catching up.
    pub advanced : u32,
    pub caught_up : u32,
    // Updates that didn't advance: missing inputs (the prediction limit or the history), or waiting for time sync.
    pub stalled : u32,
    pub waited : u32,
    pub rollbacks : u32,
    // Frames replayed by rollbacks, and the most in one.
    pub rolled_back_frames : u32,
    pub max_rollback : u32,
    pub desyncs : u32,
    pub first_desync : Option<Desync>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpdateResult {
    pub advanced : bool,
    // Frames replayed this update (0: no rollback).
    pub rolled_back : u32,
}

// A confirmed frame's inputs to the simulation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmedInputs {
    pub frame : u32,
    pub inputs : PlayerInputs,
}

#[derive(Debug, Clone)]
struct RemotePeer {
    // All their inputs up to this frame are known (frames before they joined count as known).
    last_received : u32,
    // They have all our inputs up to this frame. None until they've said (a peer that just joined).
    acked : Option<u32>,
    // Their clock in their newest message, and our clock when it arrived (for Inputs::echo).
    their_clock : u32,
    their_clock_received_at : u32,
    // Round trip in updates, averaged. None until the first sample.
    rtt : Option<f32>,
    // How many frames ahead of them we reckon we are, and their figure for how far ahead of us they are.
    ahead : f32,
    their_ahead : f32,
    // Their newest frame, from their messages (to tell if we're behind everyone).
    frame : u32,
    // Our clock when we last heard from them.
    last_heard : u32,
    // A checksum they sent for a frame we hadn't confirmed yet.
    pending_checksum : Option<(u32, u64)>,

    // The coordinator's: how far they've said they have each peer's inputs, a join or removal of theirs is
    // under way, and the welcome to resend until they answer (and when it was last sent).
    reported : [u32; MAX_PEERS],
    adding : bool,
    removing : bool,
    welcome : Option<Welcome>,
    welcome_sent_at : u32,
}

impl RemotePeer {
    fn new(last_received : u32) -> Self {
        Self {
            last_received,
            acked : None,
            their_clock : 0,
            their_clock_received_at : 0,
            rtt : None,
            ahead : 0.0,
            their_ahead : 0.0,
            frame : 0,
            last_heard : 0,
            pending_checksum : None,
            reported : [0; MAX_PEERS],
            adding : false,
            removing : false,
            welcome : None,
            welcome_sent_at : 0,
        }
    }
}

// A roster change the coordinator will put in its next frame's inputs.
#[derive(Debug, Clone, Copy)]
enum Queued {
    Add(PeerId, u32),
    Remove(PeerId),
}

// One peer's view of the game. Call update once per tick of the game loop (60 a second), with the local players'
// inputs, then send what drain_outgoing gives; pass every message that arrives to receive.
pub struct Session {
    pub config : SessionConfig,
    pub stats : SessionStats,

    seed : u32,
    // The states and inputs back to the confirmed frame: corrects inputs and replays (the rollback itself).
    timeline : Timeline,
    // update calls so far: the clock messages measure round trips with.
    now : u32,

    // Every peer's inputs by frame (inputs[frame % INPUT_RING][peer]): ours up to local_last, each remote's up to its
    // last_received. Anything else in the ring is stale.
    inputs : Vec<[PeerInput; MAX_PEERS]>,
    local_last : u32,
    // Local presses given while the session couldn't advance, kept for the next frame it does.
    pending : PeerInput,
    lives : [PeerLife; MAX_PEERS],
    // Earlier incarnations of reused peer slots, for frame-aware life/leave lookups.
    past_lives : [Vec<PeerLife>; MAX_PEERS],
    remotes : Vec<RemotePeer>,

    // Every input is known up to `committed`: what a client shows outcomes from. Only a peer being removed can change
    // a committed frame (its inputs past where the coordinator cut it off are dropped). Nothing can change up to
    // `confirmed`: it's committed, and no peer can lose an input up to it (not past `stable`, which the coordinator
    // works out and announces). confirmed <= committed <= frame.
    committed : u32,
    confirmed : u32,
    stable : u32,
    wait_frames : u32,

    // The frame each local slot's latest join went in (NEVER: none yet): join_frame.
    join_frames : [u32; MAX_LOCAL_PLAYERS],
    // The coordinator's roster changes still to send.
    queued : Vec<Queued>,
    // False until a joining session gets its welcome. True once this peer's been removed: it does nothing more.
    joined : bool,
    removed : bool,
    // The coordinator's frame when the last welcome this session received was sent.
    welcome_frame : u32,

    checksums : Vec<(u32, u64)>,
    latest_checksum : (u32, u64),
    newly_confirmed : Vec<(u32, u64)>,
    confirmed_inputs : Vec<ConfirmedInputs>,
    outgoing : Vec<(PeerId, Message)>,
}

impl Session {
    // A session from the start: every founder starts from the same state (their players already in it) and map
    // seed. The coordinator must be a founder.
    pub fn new(config : SessionConfig, state : GameState, seed : u32, founders : &[PeerId]) -> Self {
        let start = state.frame_id;
        let mut session = Self::empty(config, state, seed);

        let mut has_coordinator = false;
        let mut has_local = false;
        for founder in founders {
            session.lives[founder.0 as usize] = PeerLife::founder(start);
            has_coordinator |= *founder == COORDINATOR;
            has_local |= *founder == session.config.local_peer;
        }
        assert!(has_coordinator && has_local, "the coordinator and the local peer must be founders");

        for p in 0..session.config.peer_count {
            session.remotes[p].reported = [start; MAX_PEERS];
            if session.lives[p].is_present() {
                session.remotes[p].acked = Some(start);
            }
        }
        session.joined = true;
        session
    }

    // A machine joining a session under way: it says hello to the coordinator until it's welcomed, then catches up.
    pub fn join(config : SessionConfig, seed : u32) -> Self {
        assert!(config.local_peer != COORDINATOR);
        Self::empty(config, GameState::new(GameConfig::default()), seed)
    }

    fn empty(config : SessionConfig, state : GameState, seed : u32) -> Self {
        let peer_count = config.peer_count;
        assert!(peer_count >= 1 && peer_count <= MAX_PEERS);
        assert!((config.local_peer.0 as usize) < peer_count);
        assert!(config.max_prediction >= 1 && config.history > config.max_prediction);
        assert!(((2 * config.history + config.input_delay) as usize) < INPUT_RING / 2, "history too long for INPUT_RING");
        assert!(config.checksum_interval >= 1);

        let start = state.frame_id;
        let mut remotes = Vec::with_capacity(peer_count);
        for _ in 0..peer_count {
            remotes.push(RemotePeer::new(start));
        }

        Self {
            local_last : start + config.input_delay,
            timeline : Timeline::new(state, Map::exact_seed(seed), config.history),
            config,
            stats : SessionStats::default(),
            seed,
            now : 0,
            inputs : vec![[PeerInput::default(); MAX_PEERS]; INPUT_RING],
            pending : PeerInput::default(),
            lives : [PeerLife::ABSENT; MAX_PEERS],
            past_lives : Default::default(),
            remotes,
            committed : start,
            confirmed : start,
            stable : start,
            wait_frames : 0,
            join_frames : [NEVER; MAX_LOCAL_PLAYERS],
            queued : Vec::new(),
            joined : false,
            removed : false,
            welcome_frame : 0,
            checksums : vec![(0, 0); CHECKSUM_RING],
            latest_checksum : (0, 0),
            newly_confirmed : Vec::new(),
            confirmed_inputs : Vec::new(),
            outgoing : Vec::new(),
        }
    }

    // The current state: confirmed up to confirmed_frame, predicted after.
    pub fn state(&self) -> &GameState {
        self.timeline.top_state()
    }

    pub fn map(&self) -> &Map {
        self.timeline.map()
    }

    pub fn frame(&self) -> u32 {
        self.timeline.top_frame()
    }

    pub fn confirmed_frame(&self) -> u32 {
        self.confirmed
    }

    // The frame a local slot's latest join request went in, NEVER if it hasn't gone in yet (it waits with the slot's
    // presses for the next frame simulated). Once that frame is committed, the join's outcome is final: the player's
    // in the committed state, or the game was full.
    pub fn join_frame(&self, slot : usize) -> u32 {
        self.join_frames[slot]
    }

    // The last frame with every input (see `committed` above).
    pub fn committed_frame(&self) -> u32 {
        self.committed
    }

    // The state after a frame, while it's kept (from about the confirmed frame on).
    pub fn state_at(&self, frame : u32) -> Option<&GameState> {
        self.timeline.state_at(frame)
    }

    // What happened in a frame (core's events.rs), while it's kept (the frames after the oldest state kept). A
    // frame's events can change until it's committed, as its state can.
    pub fn events_at(&self, frame : u32) -> Option<&[Event]> {
        self.timeline.events_at(frame)
    }

    pub fn lives(&self) -> &[PeerLife] {
        &self.lives[..self.config.peer_count]
    }

    fn life_at(&self, p : usize, frame : u32) -> Option<PeerLife> {
        life_at(&self.lives, &self.past_lives, p, frame)
    }

    fn last_incarnation(&self, p : usize) -> Option<u32> {
        let mut last : Option<u32> = None;
        for life in self.past_lives[p].iter() {
            last = Some(match last {
                Some(x) => x.max(life.incarnation),
                None => life.incarnation,
            });
        }
        if self.lives[p].is_present() {
            last = Some(match last {
                Some(x) => x.max(self.lives[p].incarnation),
                None => self.lives[p].incarnation,
            });
        }
        last
    }

    // The next incarnation to assign when this peer slot joins (or rejoins after removal).
    pub fn next_incarnation(&self, peer : PeerId) -> u32 {
        let p = peer.0 as usize;
        if p >= self.peer_count() {
            return 1;
        }
        match self.last_incarnation(p) {
            Some(last) => last + 1,
            None => 1,
        }
    }

    // The coordinator's: this peer said hello, and isn't in yet.
    pub fn is_adding(&self, peer : PeerId) -> bool {
        self.remotes[peer.0 as usize].adding
    }

    // The coordinator asks for a present peer to be removed now, rather than waiting for the timeout.
    pub fn request_remove(&mut self, peer : PeerId) -> bool {
        if !self.joined || !self.is_coordinator() || self.removed {
            return false;
        }
        let p = peer.0 as usize;
        if p >= self.peer_count() || p == self.local() || !self.lives[p].is_present() || self.lives[p].is_removed() || self.remotes[p].removing {
            return false;
        }
        self.remotes[p].removing = true;
        self.queued.push(Queued::Remove(peer));
        true
    }

    // A joining session is in once it's been welcomed.
    pub fn is_joined(&self) -> bool {
        self.joined
    }

    // The coordinator's frame when this joining session's welcome was sent.
    pub fn welcome_frame(&self) -> u32 {
        self.welcome_frame
    }

    // Out of the session: the coordinator removed it, or it stopped hearing from the coordinator. It does nothing more.
    pub fn is_removed(&self) -> bool {
        self.removed
    }

    // We've had a message from this peer.
    pub fn heard_from(&self, peer : PeerId) -> bool {
        self.remotes[peer.0 as usize].their_clock > 0
    }

    pub fn rtt(&self, peer : PeerId) -> Option<f32> {
        self.remotes[peer.0 as usize].rtt
    }

    pub fn ahead_of(&self, peer : PeerId) -> f32 {
        self.remotes[peer.0 as usize].ahead
    }

    pub fn drain_outgoing(&mut self, out : &mut Vec<(PeerId, Message)>) {
        out.append(&mut self.outgoing);
    }

    // Tests and the harness: the (frame, checksum) of each frame confirmed and checksummed since the last call, with
    // config.record_for_tests.
    pub fn drain_confirmed_for_tests(&mut self, out : &mut Vec<(u32, u64)>) {
        out.append(&mut self.newly_confirmed);
    }

    // Tests and the harness: every frame confirmed since the last call, with its inputs, with config.record_for_tests.
    pub fn drain_confirmed_inputs_for_tests(&mut self, out : &mut Vec<ConfirmedInputs>) {
        out.append(&mut self.confirmed_inputs);
    }

    fn peer_count(&self) -> usize {
        self.config.peer_count
    }

    fn local(&self) -> usize {
        self.config.local_peer.0 as usize
    }

    fn is_coordinator(&self) -> bool {
        self.config.local_peer == COORDINATOR
    }

    // How far we have a peer's inputs.
    fn known_up_to(&self, p : usize) -> u32 {
        if p == self.local() {
            self.local_last
        }
        else {
            self.remotes[p].last_received
        }
    }

    // How far observer o has peer p's inputs, as far as we know (the coordinator's view).
    fn known_by(&self, o : usize, p : usize) -> u32 {
        if o == self.local() {
            self.known_up_to(p)
        }
        else {
            self.remotes[o].reported[p]
        }
    }

    // A peer we're exchanging inputs with: in the session and not removed.
    fn is_connected(&self, p : usize) -> bool {
        p != self.local() && self.lives[p].is_present() && !self.lives[p].is_removed()
    }

    pub fn receive(&mut self, message : &Message) {
        if self.removed {
            return;
        }
        match message {
            Message::Hello { from, incarnation } => self.receive_hello(*from, *incarnation),
            Message::Welcome(welcome) => self.receive_welcome(welcome),
            Message::Inputs(inputs) => self.receive_inputs(inputs),
        }
    }

    // The coordinator queues adding a machine that asks (once).
    fn receive_hello(&mut self, from : PeerId, incarnation : u32) {
        let p = from.0 as usize;
        if !self.joined || !self.is_coordinator() || p >= self.peer_count() || p == self.local() {
            return;
        }
        if (self.lives[p].is_present() && !self.lives[p].is_removed()) || self.remotes[p].adding {
            return;
        }
        if let Some(last) = self.last_incarnation(p) {
            if incarnation <= last {
                return;
            }
        }
        self.remotes[p].adding = true;
        self.queued.push(Queued::Add(from, incarnation));
    }

    fn receive_welcome(&mut self, welcome : &Welcome) {
        let peer_count = self.peer_count();
        let local = self.local();
        if self.joined || welcome.to != self.config.local_peer || welcome.from != COORDINATOR || welcome.to_incarnation != self.config.local_incarnation || welcome.inputs.len() != peer_count {
            return;
        }
        let state = match decode_state(&welcome.state) {
            Some(state) => state,
            None => return,
        };
        let mut current = [PeerLife::ABSENT; MAX_PEERS];
        let mut past : [Vec<PeerLife>; MAX_PEERS] = Default::default();
        for p in 0..peer_count {
            let all = &welcome.lives[p];
            if let Some(last) = all.last() {
                current[p] = *last;
                for life in all[..all.len() - 1].iter() {
                    past[p].push(*life);
                }
            }
        }
        let my_life = current[local];
        let coordinator_life = current[welcome.from.0 as usize];
        // A welcome that doesn't make sense (not from a coordinator of this version's protocol) is dropped.
        if my_life.incarnation != self.config.local_incarnation || my_life.from == NEVER || my_life.from == 0 {
            return;
        }
        if coordinator_life.incarnation != welcome.from_incarnation || !coordinator_life.is_present() || coordinator_life.is_removed() {
            return;
        }
        for p in 0..peer_count {
            if welcome.inputs[p].len() > INPUT_RING / 4 {
                return;
            }
        }

        let start = state.frame_id;
        let my_from = my_life.from;
        self.timeline = Timeline::new(state, Map::exact_seed(self.seed), self.config.history);
        self.lives = current;
        self.past_lives = past;
        for p in 0..peer_count {
            let mut remote = RemotePeer::new(start);
            remote.acked = Some(my_from - 1);
            remote.last_heard = self.now;
            if p == COORDINATOR.0 as usize {
                remote.frame = welcome.frame;
            }
            if p != local {
                for i in 0..welcome.inputs[p].len() {
                    let f = start + 1 + i as u32;
                    self.inputs[f as usize % INPUT_RING][p] = welcome.inputs[p][i];
                    remote.last_received = f;
                }
                let life = self.lives[p];
                if life.is_present() && life.from > start + 1 {
                    remote.last_received = remote.last_received.max(life.from - 1);
                }
            }
            self.remotes[p] = remote;
        }

        self.local_last = start.max(my_from - 1);
        self.committed = start;
        self.confirmed = start;
        self.stable = start;
        self.joined = true;
        self.welcome_frame = welcome.frame;
    }

    fn receive_inputs(&mut self, message : &Inputs) {
        let p = message.from.0 as usize;
        if !self.joined || p >= self.peer_count() || !self.is_connected(p) {
            return;
        }
        if message.incarnation != self.lives[p].incarnation {
            return;
        }

        let now = self.now;
        let frame = self.frame();
        let local_last = self.local_last;

        // Inputs are kept from the oldest frame anything still needs: storing one a whole ring past that would
        // overwrite it. Only a broken peer sends that far ahead.
        let mut oldest_needed = self.confirmed + 1;
        for i in 0..self.peer_count() {
            if self.is_connected(i) {
                if let Some(acked) = self.remotes[i].acked {
                    oldest_needed = oldest_needed.min(acked + 1);
                }
            }
        }

        if p == COORDINATOR.0 as usize && message.stable_frame > self.stable {
            self.stable = message.stable_frame;
        }

        let until = self.lives[p].until;
        let mut events = Vec::new();
        let remote = &mut self.remotes[p];
        remote.last_heard = now;
        // They're in: no more welcomes.
        remote.welcome = None;
        if message.frame > remote.frame {
            remote.frame = message.frame;
        }

        let newest = message.sent_at > remote.their_clock;
        if newest {
            remote.their_clock = message.sent_at;
            remote.their_clock_received_at = now;
        }

        if message.echo > 0 {
            let sample = now.saturating_sub(message.echo).saturating_sub(message.echo_age) as f32;
            remote.rtt = match remote.rtt {
                Some(rtt) => Some(rtt + (sample - rtt) * 0.125),
                None => Some(sample),
            };
        }

        remote.acked = match remote.acked {
            Some(acked) => Some(acked.max(message.ack_frame)),
            None => Some(message.ack_frame),
        };
        // They can't have more of ours than we've sent (a broken message would stop us resending).
        if let Some(acked) = remote.acked {
            remote.acked = Some(acked.min(local_last));
        }
        for q in 0..MAX_PEERS {
            remote.reported[q] = remote.reported[q].max(message.received[q]);
        }

        // Take inputs in order from the first we don't have. After a gap, wait for the resend.
        let last_received_before = remote.last_received;
        for i in 0..message.inputs.len() {
            let Some(f) = message.first_frame.checked_add(i as u32) else {
                break;
            };
            if f <= remote.last_received {
                continue;
            }
            if f != remote.last_received + 1 || f > until || f as usize >= oldest_needed as usize + INPUT_RING {
                break;
            }
            self.inputs[f as usize % INPUT_RING][p] = message.inputs[i];
            remote.last_received = f;
            if p == COORDINATOR.0 as usize {
                if let Some(event) = message.inputs[i].event {
                    events.push(event);
                }
            }
        }
        let last_received = remote.last_received;

        if newest {
            if let Some(rtt) = remote.rtt {
                let sample = frame as f32 - (message.frame as f32 + rtt * 0.5);
                remote.ahead += (sample - remote.ahead) * AHEAD_SMOOTHING;
            }
            remote.their_ahead = message.ahead_16ths as f32 / 16.0;
        }

        if message.checksum_frame > 0 {
            let f = message.checksum_frame;
            let ours = self.checksums[f as usize % CHECKSUM_RING];
            if ours.0 == f {
                if ours.1 != message.checksum {
                    record_desync(&mut self.stats, Desync { peer : message.from, frame : f, ours : ours.1, theirs : message.checksum });
                }
            }
            else if f > self.confirmed {
                remote.pending_checksum = Some((f, message.checksum));
            }
        }

        for event in events {
            self.apply_event(event);
            if self.removed {
                return;
            }
        }

        // Frames already simulated with a prediction for these inputs: correct them (the timeline replays the ones
        // that changed next update).
        for f in (last_received_before + 1)..=last_received.min(self.frame()) {
            let inputs = self.frame_inputs(f);
            self.timeline.correct_inputs(f, &inputs);
        }
    }

    // Every peer applies roster changes when it gets them (the coordinator when it sends them).
    fn apply_event(&mut self, event : RosterEvent) {
        let peer_count = self.peer_count();
        match event {
            RosterEvent::AddPeer { peer, incarnation, from_frame } => {
                let p = peer.0 as usize;
                if p >= peer_count || from_frame == 0 {
                    return;
                }
                if self.lives[p].is_present() && !self.lives[p].is_removed() {
                    return;
                }
                if let Some(last) = self.last_incarnation(p) {
                    if incarnation <= last {
                        return;
                    }
                }
                debug_assert!(from_frame > self.frame(), "AddPeer for frame {} at frame {}", from_frame, self.frame());

                if self.lives[p].is_present() {
                    let old = self.lives[p];
                    self.past_lives[p].push(old);
                }
                self.lives[p] = PeerLife { incarnation, from : from_frame, until : NEVER, leave_frame : NEVER };
                if p != self.local() {
                    let mut remote = RemotePeer::new(from_frame - 1);
                    remote.last_heard = self.now;
                    // Ours, they'll ask for.
                    remote.acked = None;
                    self.remotes[p] = remote;
                }
                // Everyone has their inputs before they join.
                for o in 0..peer_count {
                    if o != p {
                        self.remotes[o].reported[p] = self.remotes[o].reported[p].max(from_frame - 1);
                    }
                }
            }
            RosterEvent::RemovePeer { peer, incarnation, last_frame, leave_frame } => {
                let p = peer.0 as usize;
                if p >= peer_count || !self.lives[p].is_present() || self.lives[p].is_removed() || self.lives[p].incarnation != incarnation {
                    return;
                }
                debug_assert!(last_frame >= self.confirmed, "RemovePeer back to frame {}, confirmed {}", last_frame, self.confirmed);
                self.lives[p].until = last_frame;
                self.lives[p].leave_frame = leave_frame;
                if p == self.local() {
                    self.removed = true;
                    return;
                }

                // Frames after last_frame were simulated with their inputs or a prediction of them: now they have none.
                let top = self.frame();
                let mut f = last_frame.saturating_add(1);
                while f <= top {
                    let inputs = self.frame_inputs(f);
                    self.timeline.correct_inputs(f, &inputs);
                    f += 1;
                }
            }
        }
    }

    pub fn update(&mut self, local : PeerInput) -> UpdateResult {
        self.now += 1;
        self.stats.updates += 1;

        if !self.joined {
            if (self.now - 1) % RESEND_INTERVAL == 0 {
                self.outgoing.push((COORDINATOR, Message::Hello { from : self.config.local_peer, incarnation : self.config.local_incarnation }));
            }
            return UpdateResult::default();
        }
        if self.removed {
            return UpdateResult::default();
        }

        // A slot's first press since our last input is kept for the next; a slot asking to join presses nothing.
        for slot in 0..MAX_LOCAL_PLAYERS {
            if local.joins(slot) {
                self.pending.join(slot, local.bots & (1 << slot) != 0);
            }
            else if self.pending.inputs[slot] == Input::None && !self.pending.joins(slot) {
                self.pending.inputs[slot] = local.inputs[slot];
            }
        }

        let rolled_back = self.replay();
        if self.is_coordinator() {
            self.check_disconnects();
        }
        else if self.now - self.remotes[COORDINATOR.0 as usize].last_heard > self.config.disconnect_timeout {
            // The coordinator's gone, or has removed us (and stopped sending): the session's over for us.
            self.removed = true;
            return UpdateResult::default();
        }
        self.update_confirmed();

        let mut advanced = false;
        if self.wait_frames > 0 {
            self.wait_frames -= 1;
            self.stats.waited += 1;
        }
        else if !self.can_advance() {
            self.stats.stalled += 1;
        }
        else {
            self.advance(true);
            advanced = true;
            self.update_confirmed();
        }

        // A roster change can't wait for the coordinator to advance: it may be stalled by the peer it's removing. It
        // goes in an input ahead of the frames simulated (an input sent early is only known sooner).
        if !advanced && self.is_coordinator() && !self.queued.is_empty() {
            let target = self.local_last + 1;
            self.write_local_input(target, PeerInput::default());
        }

        // Behind everyone (joining): simulate the frames we have every input for.
        let mut caught_up = 0;
        while caught_up < MAX_CATCH_UP && !self.removed && self.should_catch_up() {
            self.advance(false);
            caught_up += 1;
        }
        if caught_up > 0 {
            self.stats.caught_up += caught_up;
            self.update_confirmed();
        }

        if self.config.time_sync && self.now % SYNC_INTERVAL == 0 {
            self.recommend_wait();
        }

        self.send();

        UpdateResult {
            advanced,
            rolled_back,
        }
    }

    fn replay(&mut self) -> u32 {
        let rolled_back = self.timeline.replay();
        if rolled_back > 0 {
            self.stats.rollbacks += 1;
            self.stats.rolled_back_frames += rolled_back;
            self.stats.max_rollback = self.stats.max_rollback.max(rolled_back);
        }
        rolled_back
    }

    // The next frame is within max_prediction of the last frame with every input, and within history of the last
    // confirmed frame (so anything that can still change is in the timeline).
    fn can_advance(&self) -> bool {
        let next = self.frame() + 1;
        next <= self.committed + self.config.max_prediction && next <= self.confirmed + self.config.history
    }

    fn should_catch_up(&self) -> bool {
        let next = self.frame() + 1;
        if next > self.local_last || next > self.confirmed + self.config.history {
            return false;
        }

        let mut any = false;
        for p in 0..self.peer_count() {
            if !self.is_connected(p) {
                continue;
            }
            if self.life_at(p, next).is_some() && next > self.remotes[p].last_received {
                return false;
            }
            // Only while every peer we've heard from is ahead of us.
            let remote = &self.remotes[p];
            if remote.frame > 0 {
                if remote.frame <= next + 1 {
                    return false;
                }
                any = true;
            }
        }
        any
    }

    // Simulates the next frame, giving it the local players' inputs (unless catching up: with input_delay, the
    // inputs given now are for a later frame).
    fn advance(&mut self, with_local : bool) {
        let next = self.frame() + 1;

        if with_local {
            let target = next + self.config.input_delay;
            if target > self.local_last {
                let input = self.pending;
                self.pending = PeerInput::default();
                self.write_local_input(target, input);
            }
        }

        let inputs = self.frame_inputs(next);
        self.timeline.tick(inputs);
        self.stats.advanced += 1;
    }

    // Our input for frame `target`, with the coordinator's next roster change if it has one. Frames skipped up to it
    // (joining, catching up) get no input.
    fn write_local_input(&mut self, target : u32, mut input : PeerInput) {
        let local = self.local();
        while self.local_last + 1 < target {
            self.local_last += 1;
            self.inputs[self.local_last as usize % INPUT_RING][local] = PeerInput::default();
        }

        if self.is_coordinator() && !self.queued.is_empty() {
            let queued = self.queued.remove(0);
            input.event = Some(self.make_event(queued, target));
        }

        self.local_last = target;
        self.inputs[target as usize % INPUT_RING][local] = input;
        for slot in 0..MAX_LOCAL_PLAYERS {
            if input.joins(slot) {
                self.join_frames[slot] = target;
            }
        }

        if let Some(event) = input.event {
            self.apply_event(event);
            if let RosterEvent::AddPeer { peer, .. } = event {
                self.prepare_welcome(peer.0 as usize);
            }
            // A removal corrects frames already simulated.
            self.replay();
        }
    }

    fn make_event(&self, queued : Queued, frame : u32) -> RosterEvent {
        let effect_frame = frame + self.config.max_prediction + ROSTER_LEAD_FRAMES;
        match queued {
            Queued::Add(peer, incarnation) => RosterEvent::AddPeer { peer, incarnation, from_frame : effect_frame },
            Queued::Remove(peer) => {
                // Up to the last frame every other peer has (so none need inputs from another), which is never before
                // a frame any peer could have confirmed (the stable frame is the least of these over every peer).
                let p = peer.0 as usize;
                let mut last_frame = NEVER;
                for o in 0..self.peer_count() {
                    if o == p || !self.lives[o].is_present() || self.lives[o].is_removed() {
                        continue;
                    }
                    last_frame = last_frame.min(self.known_by(o, p));
                }
                debug_assert!(last_frame >= self.stable);
                last_frame = last_frame.max(self.stable).min(self.lives[p].until);
                RosterEvent::RemovePeer { peer, incarnation : self.lives[p].incarnation, last_frame, leave_frame : effect_frame }
            }
        }
    }

    // What a joining machine needs: a confirmed state (no peer can lose anything up to it) and every input since.
    fn prepare_welcome(&mut self, p : usize) {
        let peer_count = self.peer_count();
        let start = self.confirmed;
        let state = match self.timeline.state_at(start) {
            Some(state) => encode_state(state),
            None => panic!("confirmed frame {} isn't kept (top {})", start, self.frame()),
        };

        let mut inputs = Vec::with_capacity(peer_count);
        for q in 0..peer_count {
            let known = self.known_up_to(q);
            let mut list = Vec::new();
            let mut f = start + 1;
            while f <= known {
                list.push(self.inputs[f as usize % INPUT_RING][q]);
                f += 1;
            }
            inputs.push(list);
            if q != p {
                self.remotes[p].reported[q] = self.remotes[p].reported[q].max(known);
            }
        }

        let mut all_lives : [Vec<PeerLife>; MAX_PEERS] = Default::default();
        for q in 0..peer_count {
            let mut lives = self.past_lives[q].clone();
            if self.lives[q].is_present() {
                lives.push(self.lives[q]);
            }
            all_lives[q] = lives;
        }
        self.remotes[p].welcome = Some(Welcome {
            from : self.config.local_peer,
            from_incarnation : self.lives[self.local()].incarnation,
            to : PeerId(p as u8),
            to_incarnation : self.lives[p].incarnation,
            frame : self.frame(),
            lives : all_lives,
            state,
            inputs,
        });
        self.remotes[p].welcome_sent_at = 0;
    }

    // The coordinator removes peers it hasn't heard from for a while.
    fn check_disconnects(&mut self) {
        for p in 0..self.peer_count() {
            if !self.is_connected(p) || self.remotes[p].removing {
                continue;
            }
            if self.now - self.remotes[p].last_heard > self.config.disconnect_timeout {
                let _ = self.request_remove(PeerId(p as u8));
            }
        }
    }

    // A frame's inputs as far as they're known: every active peer's we have, and no new press (the prediction) for
    // the rest; with the players of peers joining or leaving at it.
    fn frame_inputs(&self, f : u32) -> PlayerInputs {
        let peer_count = self.peer_count();
        let mut peer_inputs = [PeerInput::default(); MAX_PEERS];
        for p in 0..peer_count {
            if self.life_at(p, f).is_some() && f <= self.known_up_to(p) {
                peer_inputs[p] = self.inputs[f as usize % INPUT_RING][p];
            }
        }
        frame_player_inputs(peer_count, &self.lives[..peer_count], &self.past_lives[..peer_count], f, &peer_inputs[..peer_count])
    }

    // Moves the committed and confirmed frames on, checksumming (and recording) the newly confirmed frames and
    // comparing them with any checksums peers sent for them.
    fn update_confirmed(&mut self) {
        let peer_count = self.peer_count();
        let top = self.frame();

        let mut committed = top;
        for p in 0..peer_count {
            if p == self.local() || !self.lives[p].is_present() {
                continue;
            }
            let known = self.remotes[p].last_received;
            if known < self.lives[p].until {
                committed = committed.min(known);
            }
        }
        self.committed = committed;

        if self.is_coordinator() {
            self.update_stable();
        }

        let confirmed = committed.min(self.stable);
        if confirmed <= self.confirmed {
            return;
        }

        for f in (self.confirmed + 1)..=confirmed {
            if self.config.record_for_tests {
                let inputs = match self.timeline.inputs_at(f) {
                    Some(inputs) => inputs.clone(),
                    None => panic!("confirmed frame {}'s inputs aren't kept (top {})", f, top),
                };
                self.confirmed_inputs.push(ConfirmedInputs { frame : f, inputs });
            }

            if f % self.config.checksum_interval != 0 {
                continue;
            }

            let state = match self.timeline.state_at(f) {
                Some(state) => state,
                None => panic!("confirmed frame {} is no longer kept", f),
            };
            let sum = checksum(state);
            self.checksums[f as usize % CHECKSUM_RING] = (f, sum);
            self.latest_checksum = (f, sum);
            if self.config.record_for_tests {
                self.newly_confirmed.push((f, sum));
            }

            for p in 0..peer_count {
                if let Some((their_frame, theirs)) = self.remotes[p].pending_checksum {
                    if their_frame == f {
                        self.remotes[p].pending_checksum = None;
                        if theirs != sum {
                            record_desync(&mut self.stats, Desync { peer : PeerId(p as u8), frame : f, ours : sum, theirs });
                        }
                    }
                }
            }
        }

        self.confirmed = confirmed;
        self.prune_past_lives();
    }

    // Past lives are only needed while frames they could affect are still in the timeline history.
    fn prune_past_lives(&mut self) {
        let oldest = self.timeline.oldest_frame();
        for p in 0..self.peer_count() {
            let lives = &mut self.past_lives[p];
            let mut i = 0;
            while i < lives.len() {
                let life = lives[i];
                if life.until != NEVER && life.until < oldest && life.leave_frame != NEVER && life.leave_frame < oldest {
                    lives.remove(i);
                }
                else {
                    i += 1;
                }
            }
        }
    }

    // The coordinator's stable frame: the last frame every peer in the session has every input for (as far as
    // they've told it). A peer it removes keeps its inputs up to at least here, so no peer that confirmed frames up
    // to here can see them change.
    fn update_stable(&mut self) {
        let peer_count = self.peer_count();
        let mut stable = self.committed;
        for p in 0..peer_count {
            let until = self.lives[p].until;
            if !self.lives[p].is_present() {
                continue;
            }
            for o in 0..peer_count {
                if o == p || !self.lives[o].is_present() || self.lives[o].is_removed() {
                    continue;
                }
                let known = self.known_by(o, p);
                if known < until {
                    stable = stable.min(known);
                }
            }
        }
        if stable > self.stable {
            self.stable = stable;
        }
    }

    fn recommend_wait(&mut self) {
        let mut worst = 0.0f32;
        for p in 0..self.peer_count() {
            let remote = &self.remotes[p];
            if self.is_connected(p) && remote.rtt.is_some() {
                worst = worst.max((remote.ahead - remote.their_ahead) * 0.5);
            }
        }

        if worst >= 1.0 {
            self.wait_frames = (worst.round() as u32).min(MAX_WAIT_FRAMES);
        }
    }

    // A message to every peer in the session: all our inputs they haven't acknowledged, and the rest of what we know.
    // The coordinator also resends welcomes until they're answered.
    fn send(&mut self) {
        let peer_count = self.peer_count();
        let local = self.local();

        let mut received = [0; MAX_PEERS];
        for q in 0..peer_count {
            received[q] = self.known_up_to(q);
        }
        let stable_frame = if self.is_coordinator() { self.stable } else { 0 };

        for p in 0..peer_count {
            if !self.is_connected(p) {
                continue;
            }

            if self.remotes[p].welcome.is_some() {
                let sent_at = self.remotes[p].welcome_sent_at;
                if sent_at == 0 || self.now - sent_at >= RESEND_INTERVAL {
                    self.remotes[p].welcome_sent_at = self.now;
                    if let Some(welcome) = &self.remotes[p].welcome {
                        self.outgoing.push((PeerId(p as u8), Message::Welcome(welcome.clone())));
                    }
                }
            }

            let remote = &self.remotes[p];
            let first_frame = match remote.acked {
                Some(acked) => acked + 1,
                None => continue,
            };
            debug_assert!(self.local_last + 1 - first_frame.min(self.local_last + 1) < INPUT_RING as u32);
            let mut inputs = Vec::new();
            let mut f = first_frame;
            while f <= self.local_last {
                inputs.push(self.inputs[f as usize % INPUT_RING][local]);
                f += 1;
            }

            let echo_age = if remote.their_clock > 0 { self.now - remote.their_clock_received_at } else { 0 };
            let message = Inputs {
                from : self.config.local_peer,
                incarnation : self.config.local_incarnation,
                sent_at : self.now,
                echo : remote.their_clock,
                echo_age,
                frame : self.frame(),
                ahead_16ths : (remote.ahead * 16.0).round() as i32,
                ack_frame : remote.last_received,
                received,
                stable_frame,
                first_frame,
                inputs,
                checksum_frame : self.latest_checksum.0,
                checksum : self.latest_checksum.1,
            };
            self.outgoing.push((PeerId(p as u8), Message::Inputs(message)));
        }
    }
}

fn record_desync(stats : &mut SessionStats, desync : Desync) {
    stats.desyncs += 1;
    if stats.first_desync.is_none() {
        stats.first_desync = Some(desync);
    }
}

#[cfg(test)]
mod tests;
