use crossy_multi_core::{Input, Join, PlayerId, PlayerInputs};

pub const MAX_PEERS : usize = 4;

// Players sharing one machine (couch players on one peer). The game takes MAX_PLAYERS (core) in all.
pub const MAX_LOCAL_PLAYERS : usize = 8;

// The peer in charge of who's in the session: it decides machines joining and leaving, and when frames are final.
pub const COORDINATOR : PeerId = PeerId(0);

// A frame that never comes (a peer not yet in the session, or not removed).
pub const NEVER : u32 = u32::MAX;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PeerId(pub u8);

// A change to which machines are in the session. Only the coordinator makes them, in its own inputs, so every peer
// gets them in the same order and none can change once sent. Each takes effect more than max_prediction frames after the frame
// it's in: no peer can simulate that far without the coordinator's input for that frame (the prediction limit), so
// every peer knows of the change before simulating any frame it affects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RosterEvent {
    // A machine joins: its inputs count from from_frame (its players join the game by asking).
    AddPeer { peer : PeerId, from_frame : u32 },
    // A machine has gone: its inputs count up to last_frame (none after), and its players leave the game at
    // leave_frame. Every other peer has its inputs up to last_frame, and no peer has confirmed a frame past it.
    RemovePeer { peer : PeerId, last_frame : u32, leave_frame : u32 },
}

// One peer's input for one frame: one per local player slot, the slots asking to join the game (bit per slot; bots:
// those joining as bots), and (the coordinator's only) a roster change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerInput {
    pub inputs : [Input; MAX_LOCAL_PLAYERS],
    pub joins : u8,
    pub bots : u8,
    pub event : Option<RosterEvent>,
}

impl Default for PeerInput {
    fn default() -> Self {
        Self {
            inputs : [Input::None; MAX_LOCAL_PLAYERS],
            joins : 0,
            bots : 0,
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
        self.joins == 0 && self.event.is_none()
    }

    // Asks for a slot's player to join the game (a bot if bot). A joining slot presses nothing that frame (a join
    // is all its message carries).
    pub fn join(&mut self, slot : usize, bot : bool) {
        self.inputs[slot] = Input::None;
        self.joins |= 1 << slot;
        if bot {
            self.bots |= 1 << slot;
        }
    }

    pub fn joins(&self, slot : usize) -> bool {
        self.joins & (1 << slot) != 0
    }
}

// When a peer is in the session, as every peer agrees (from the coordinator's roster events).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerLife {
    // Its inputs count for frames from to until (NEVER: not in the session yet, or not removed).
    pub from : u32,
    pub until : u32,
    // The frame its players leave the game (all of them: they join one by one, by asking).
    pub leave_frame : u32,
}

impl PeerLife {
    pub const ABSENT : PeerLife = PeerLife { from : NEVER, until : NEVER, leave_frame : NEVER };

    // In the session from its start state (at frame start).
    pub fn founder(start : u32) -> Self {
        Self { from : start + 1, until : NEVER, leave_frame : NEVER }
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

// The player a peer's slot drives: its owner, the peer and slot packed into the id. Core never unpacks it.
pub fn player_id(peer : PeerId, slot : usize) -> PlayerId {
    PlayerId(peer.0 * MAX_LOCAL_PLAYERS as u8 + slot as u8)
}

// The peer a player is driven from.
pub fn peer_of(player : PlayerId) -> PeerId {
    PeerId(player.0 / MAX_LOCAL_PLAYERS as u8)
}

// The simulation's inputs for one frame: each active peer's slots' inputs (by player id: player_id), the players
// asking to join, and the players of a peer leaving at this frame. Every slot's input is set, so the inputs compare
// equal whichever were pressed.
pub fn frame_player_inputs(peer_count : usize, lives : &[PeerLife], frame : u32, inputs : &[PeerInput]) -> PlayerInputs {
    let mut player_inputs = PlayerInputs::new();
    for peer in 0..peer_count {
        let life = &lives[peer];
        let active = life.active_at(frame);
        for slot in 0..MAX_LOCAL_PLAYERS {
            let player = player_id(PeerId(peer as u8), slot);
            let input = if active { inputs[peer].inputs[slot] } else { Input::None };
            player_inputs.set(player, input);
            if active && inputs[peer].joins(slot) {
                player_inputs.joins.push(Join { player, bot : inputs[peer].bots & (1 << slot) != 0 });
            }
            if life.leave_frame == frame {
                player_inputs.leaves.push(player);
            }
        }
    }
    player_inputs
}

// The same for a fixed session: every peer active from the start.
pub fn player_inputs(inputs : &[PeerInput]) -> PlayerInputs {
    let lives = [PeerLife::founder(0); MAX_PEERS];
    frame_player_inputs(inputs.len(), &lives, 1, inputs)
}
