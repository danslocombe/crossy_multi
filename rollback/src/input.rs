use crossy_multi_core::{Input, PlayerId, PlayerInputs};

pub const MAX_PEERS : usize = 4;

// Players sharing one machine (couch players on one peer).
pub const MAX_LOCAL_PLAYERS : usize = 4;

// The peer in charge of who's in the session: it decides machines joining and leaving, and when frames are final.
pub const COORDINATOR : PeerId = PeerId(0);

// A frame that never comes (a peer not yet in the session, or not removed).
pub const NEVER : u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerId(pub u8);

// A change to who's in the session. Only the coordinator makes them, in its own inputs, so every peer gets them in
// the same order and none can change once sent. Each takes effect more than max_prediction frames after the frame
// it's in: no peer can simulate that far without the coordinator's input for that frame (the prediction limit), so
// every peer knows of the change before simulating any frame it affects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RosterEvent {
    // A machine joins: its inputs count from from_frame, when its players join the game.
    AddPeer { peer : PeerId, from_frame : u32 },
    // A machine has gone: its inputs count up to last_frame (none after), and its players leave the game at
    // leave_frame. Every other peer has its inputs up to last_frame, and no peer has confirmed a frame past it.
    RemovePeer { peer : PeerId, last_frame : u32, leave_frame : u32 },
}

// One peer's input for one frame: one per local player slot, and (the coordinator's only) a roster change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerInput {
    pub inputs : [Input; MAX_LOCAL_PLAYERS],
    pub event : Option<RosterEvent>,
}

impl Default for PeerInput {
    fn default() -> Self {
        Self {
            inputs : [Input::None; MAX_LOCAL_PLAYERS],
            event : None,
        }
    }
}

impl PeerInput {
    pub fn is_empty(&self) -> bool {
        for input in self.inputs {
            if input != Input::None {
                return false;
            }
        }
        self.event.is_none()
    }
}

// When a peer is in the session, as every peer agrees (from the coordinator's roster events).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerLife {
    // Its inputs count for frames from to until (NEVER: not in the session yet, or not removed).
    pub from : u32,
    pub until : u32,
    // The frames its players join the game (NEVER for peers whose players are in the start state) and leave it.
    pub join_frame : u32,
    pub leave_frame : u32,
}

impl PeerLife {
    pub const ABSENT : PeerLife = PeerLife { from : NEVER, until : NEVER, join_frame : NEVER, leave_frame : NEVER };

    // In the session from its start state (at frame start), players and all.
    pub fn founder(start : u32) -> Self {
        Self { from : start + 1, until : NEVER, join_frame : NEVER, leave_frame : NEVER }
    }

    // Added to the session at some point (maybe since removed).
    pub fn is_present(&self) -> bool {
        self.from != NEVER
    }

    pub fn is_removed(&self) -> bool {
        self.until != NEVER
    }

    pub fn active_at(&self, frame : u32) -> bool {
        self.from != NEVER && self.from <= frame && frame <= self.until
    }
}

// Which player each peer's slots drive, for every peer that might be in the session. The same on every peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roster {
    pub peers : Vec<[Option<PlayerId>; MAX_LOCAL_PLAYERS]>,
}

impl Roster {
    // Peer i drives players_per_peer players, numbered from i * players_per_peer.
    pub fn simple(peer_count : usize, players_per_peer : usize) -> Self {
        assert!(peer_count <= MAX_PEERS && players_per_peer <= MAX_LOCAL_PLAYERS);
        let mut peers = Vec::with_capacity(peer_count);
        for peer in 0..peer_count {
            let mut slots = [None; MAX_LOCAL_PLAYERS];
            for slot in 0..players_per_peer {
                slots[slot] = Some(PlayerId((peer * players_per_peer + slot) as u8));
            }
            peers.push(slots);
        }
        Self { peers }
    }

    pub fn peer_count(&self) -> usize {
        self.peers.len()
    }
}

// The simulation's inputs for one frame: each active peer's players' inputs (indexed by peer id), and the players
// of peers joining or leaving at this frame. Every roster player's input is set, so the inputs compare equal
// whichever were pressed.
pub fn frame_player_inputs(roster : &Roster, lives : &[PeerLife], frame : u32, inputs : &[PeerInput]) -> PlayerInputs {
    let mut player_inputs = PlayerInputs::new();
    for peer in 0..roster.peers.len() {
        let life = &lives[peer];
        for slot in 0..MAX_LOCAL_PLAYERS {
            if let Some(player_id) = roster.peers[peer][slot] {
                let input = if life.active_at(frame) { inputs[peer].inputs[slot] } else { Input::None };
                player_inputs.set(player_id, input);
                if life.join_frame == frame {
                    player_inputs.joins.push(player_id);
                }
                if life.leave_frame == frame {
                    player_inputs.leaves.push(player_id);
                }
            }
        }
    }
    player_inputs
}

// The same for a fixed session: every peer active from the start.
pub fn player_inputs(roster : &Roster, inputs : &[PeerInput]) -> PlayerInputs {
    let lives = [PeerLife::founder(0); MAX_PEERS];
    frame_player_inputs(roster, &lives, 1, inputs)
}
