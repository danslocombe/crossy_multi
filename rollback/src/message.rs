use crossy_multi_core::Input;
use crate::input::{PeerId, PeerInput, PeerLife, RosterEvent, MAX_LOCAL_PLAYERS, MAX_PEERS, NEVER};

// What one peer sends another. Any message can be lost, duplicated or reordered: inputs are resent until
// acknowledged, hellos and welcomes until answered.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Inputs(Inputs),
    // A machine asking the coordinator to join the session.
    Hello { from : PeerId, incarnation : u32 },
    // The coordinator's answer: everything a joining machine needs to start.
    Welcome(Welcome),
}

// Sent every update to every peer in the session.
#[derive(Debug, Clone, PartialEq)]
pub struct Inputs {
    pub from : PeerId,
    pub incarnation : u32,

    // The sender's clock (its update count, from 1) when it sent this, and the latest clock it has from the
    // recipient (0 for none) with how many updates ago it got it: the recipient's round trip is its clock now, less
    // echo, less echo_age.
    pub sent_at : u32,
    pub echo : u32,
    pub echo_age : u32,

    // The sender's frame when it sent this, and how far it reckons it's ahead of the recipient, in 1/16ths of a
    // frame (averaged).
    pub frame : u32,
    pub ahead_16ths : i32,

    // The sender has all the recipient's inputs up to this frame: the recipient can stop resending them.
    pub ack_frame : u32,
    // How far the sender has every peer's inputs (itself: how far it's given its own). The coordinator works out
    // which frames are final from these.
    pub received : [u32; MAX_PEERS],
    // From the coordinator: no peer's inputs up to this frame can change (0 from anyone else).
    pub stable_frame : u32,

    // The sender's inputs for frames first_frame, first_frame + 1, ...
    pub first_frame : u32,
    pub inputs : Vec<PeerInput>,

    // The checksum of the sender's state at one of its confirmed frames, for desync detection (frame 0: none).
    pub checksum_frame : u32,
    pub checksum : u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Welcome {
    pub from : PeerId,
    pub from_incarnation : u32,
    pub to : PeerId,
    pub to_incarnation : u32,
    // The coordinator's frame when it sent this (the joiner catches up towards it).
    pub frame : u32,
    pub lives : [Vec<PeerLife>; MAX_PEERS],
    // A confirmed state (encode_state) to start from: its frame is final for every peer.
    pub state : Vec<u8>,
    // inputs[peer]: that peer's inputs from the state's frame + 1 on, as far as the coordinator has them.
    pub inputs : Vec<Vec<PeerInput>>,
}

impl Message {
    pub fn from(&self) -> PeerId {
        match self {
            Message::Inputs(inputs) => inputs.from,
            Message::Hello { from, .. } => *from,
            Message::Welcome(welcome) => welcome.from,
        }
    }
}

// The encoding: a version byte, a kind byte, then the fields in order, integers as LEB128 varints (signed ones
// zigzagged). In Inputs, frames other than `frame` are sent as differences from it, and each frame's inputs as one
// varint with 3 bits per slot (an input, or a join: INPUT_JOIN, INPUT_JOIN_BOT) and a bit for a roster event (which
// follows), so a frame with no presses is one byte; the checksum is 8 bytes, only sent with a checksum frame. A message a few frames behind is about 25 bytes.
// NEVER is sent as 0, other frames as frame + 1, where a frame can be NEVER.
//
// Bump VERSION whenever this changes: messages from other versions are dropped.
const VERSION : u8 = 4;
pub const MESSAGE_VERSION : u8 = VERSION;

const KIND_INPUTS : u8 = 0;
const KIND_HELLO : u8 = 1;
const KIND_WELCOME : u8 = 2;

const EVENT_BIT : u64 = 1 << (3 * MAX_LOCAL_PLAYERS);
// A slot's 3 bits: an input (0 to 4), or asking to join (a press that joins doesn't also move: the joining machine
// sends nothing for a player until their join is committed).
const INPUT_JOIN : u64 = 5;
const INPUT_JOIN_BOT : u64 = 6;
const EVENT_ADD_PEER : u8 = 0;
const EVENT_REMOVE_PEER : u8 = 1;

impl Message {
    // Appends the message's bytes to `out`.
    pub fn encode(&self, out : &mut Vec<u8>) {
        out.push(VERSION);
        match self {
            Message::Inputs(m) => {
                out.push(KIND_INPUTS);
                out.push(m.from.0);
                write_varint(out, m.incarnation as u64);
                write_varint(out, m.sent_at as u64);
                write_varint(out, m.echo as u64);
                write_varint(out, m.echo_age as u64);
                write_varint(out, m.frame as u64);
                write_signed(out, m.ahead_16ths as i64);
                write_signed(out, m.ack_frame as i64 - m.frame as i64);
                for received in m.received {
                    write_signed(out, received as i64 - m.frame as i64);
                }
                write_signed(out, m.stable_frame as i64 - m.frame as i64);
                write_signed(out, m.first_frame as i64 - m.frame as i64);
                write_varint(out, m.inputs.len() as u64);
                for input in m.inputs.iter() {
                    write_input(out, input);
                }
                write_varint(out, m.checksum_frame as u64);
                if m.checksum_frame != 0 {
                    out.extend_from_slice(&m.checksum.to_le_bytes());
                }
            }
            Message::Hello { from, incarnation } => {
                out.push(KIND_HELLO);
                out.push(from.0);
                write_varint(out, *incarnation as u64);
            }
            Message::Welcome(w) => {
                out.push(KIND_WELCOME);
                out.push(w.from.0);
                out.push(w.to.0);
                write_varint(out, w.from_incarnation as u64);
                write_varint(out, w.to_incarnation as u64);
                write_varint(out, w.frame as u64);
                for slot_lives in w.lives.iter() {
                    write_varint(out, slot_lives.len() as u64);
                    for life in slot_lives.iter() {
                        write_varint(out, life.incarnation as u64);
                        write_frame(out, life.from);
                        write_frame(out, life.until);
                        write_frame(out, life.leave_frame);
                    }
                }
                write_varint(out, w.state.len() as u64);
                out.extend_from_slice(&w.state);
                write_varint(out, w.inputs.len() as u64);
                for peer_inputs in w.inputs.iter() {
                    write_varint(out, peer_inputs.len() as u64);
                    for input in peer_inputs.iter() {
                        write_input(out, input);
                    }
                }
            }
        }
    }

    // None for bytes that aren't exactly one message of this version: they're dropped like a lost packet.
    pub fn decode(bytes : &[u8]) -> Option<Self> {
        let mut r = Reader { bytes, at : 0 };
        if r.byte()? != VERSION {
            return None;
        }

        let message = match r.byte()? {
            KIND_INPUTS => {
                let from = r.peer()?;
                let incarnation = r.u32()?;
                let sent_at = r.u32()?;
                let echo = r.u32()?;
                let echo_age = r.u32()?;
                let frame = r.u32()?;
                let ahead_16ths = i32::try_from(r.signed()?).ok()?;
                let ack_frame = r.frame_from(frame)?;
                let mut received = [0; MAX_PEERS];
                for i in 0..MAX_PEERS {
                    received[i] = r.frame_from(frame)?;
                }
                let stable_frame = r.frame_from(frame)?;
                let first_frame = r.frame_from(frame)?;
                let inputs = r.inputs()?;
                let checksum_frame = r.u32()?;
                let mut checksum = 0;
                if checksum_frame != 0 {
                    checksum = r.u64_le()?;
                }
                Message::Inputs(Inputs {
                    from,
                    incarnation,
                    sent_at,
                    echo,
                    echo_age,
                    frame,
                    ahead_16ths,
                    ack_frame,
                    received,
                    stable_frame,
                    first_frame,
                    inputs,
                    checksum_frame,
                    checksum,
                })
            }
            KIND_HELLO => {
                let from = r.peer()?;
                let incarnation = r.u32()?;
                Message::Hello { from, incarnation }
            }
            KIND_WELCOME => {
                let from = r.peer()?;
                let to = r.peer()?;
                let from_incarnation = r.u32()?;
                let to_incarnation = r.u32()?;
                let frame = r.u32()?;
                let mut lives : [Vec<PeerLife>; MAX_PEERS] = Default::default();
                for slot_lives in lives.iter_mut() {
                    let count = r.varint()? as usize;
                    if count > r.bytes.len() - r.at {
                        return None;
                    }
                    for _ in 0..count {
                        slot_lives.push(PeerLife {
                            incarnation : r.u32()?,
                            from : r.frame()?,
                            until : r.frame()?,
                            leave_frame : r.frame()?,
                        });
                    }
                }
                let state_len = r.varint()? as usize;
                let state = r.take(state_len)?.to_vec();
                let peer_count = r.varint()? as usize;
                if peer_count > MAX_PEERS {
                    return None;
                }
                let mut inputs = Vec::with_capacity(peer_count);
                for _ in 0..peer_count {
                    inputs.push(r.inputs()?);
                }
                Message::Welcome(Welcome { from, from_incarnation, to, to_incarnation, frame, lives, state, inputs })
            }
            _ => return None,
        };

        if r.at != bytes.len() {
            return None;
        }
        Some(message)
    }
}

fn input_bits(input : Input) -> u64 {
    match input {
        Input::None => 0,
        Input::Up => 1,
        Input::Left => 2,
        Input::Right => 3,
        Input::Down => 4,
    }
}

fn write_input(out : &mut Vec<u8>, input : &PeerInput) {
    let mut packed = 0;
    for slot in 0..MAX_LOCAL_PLAYERS {
        let bits = if !input.joins(slot) {
            input_bits(input.inputs[slot])
        }
        else if input.bots & (1 << slot) != 0 {
            INPUT_JOIN_BOT
        }
        else {
            INPUT_JOIN
        };
        packed |= bits << (3 * slot);
    }
    if input.event.is_some() {
        packed |= EVENT_BIT;
    }
    write_varint(out, packed);

    match input.event {
        Some(RosterEvent::AddPeer { peer, incarnation, from_frame }) => {
            out.push(EVENT_ADD_PEER);
            out.push(peer.0);
            write_varint(out, incarnation as u64);
            write_varint(out, from_frame as u64);
        }
        Some(RosterEvent::RemovePeer { peer, incarnation, last_frame, leave_frame }) => {
            out.push(EVENT_REMOVE_PEER);
            out.push(peer.0);
            write_varint(out, incarnation as u64);
            write_varint(out, last_frame as u64);
            write_varint(out, leave_frame as u64);
        }
        None => {}
    }
}

fn write_frame(out : &mut Vec<u8>, frame : u32) {
    if frame == NEVER {
        write_varint(out, 0);
    }
    else {
        write_varint(out, frame as u64 + 1);
    }
}

fn write_varint(out : &mut Vec<u8>, mut x : u64) {
    while x >= 0x80 {
        out.push((x as u8) | 0x80);
        x >>= 7;
    }
    out.push(x as u8);
}

fn write_signed(out : &mut Vec<u8>, x : i64) {
    write_varint(out, ((x << 1) ^ (x >> 63)) as u64);
}

struct Reader<'a> {
    bytes : &'a [u8],
    at : usize,
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.at)?;
        self.at += 1;
        Some(byte)
    }

    fn take(&mut self, len : usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(len)?;
        let bytes = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(bytes)
    }

    fn peer(&mut self) -> Option<PeerId> {
        let peer = self.byte()?;
        if (peer as usize) < MAX_PEERS {
            Some(PeerId(peer))
        }
        else {
            None
        }
    }

    fn varint(&mut self) -> Option<u64> {
        let mut x : u64 = 0;
        let mut shift = 0;
        loop {
            let byte = self.byte()?;
            if shift == 63 && byte > 1 {
                return None;
            }
            x |= ((byte & 0x7f) as u64) << shift;
            if byte & 0x80 == 0 {
                return Some(x);
            }
            shift += 7;
            if shift > 63 {
                return None;
            }
        }
    }

    fn u32(&mut self) -> Option<u32> {
        u32::try_from(self.varint()?).ok()
    }

    fn signed(&mut self) -> Option<i64> {
        let x = self.varint()?;
        Some(((x >> 1) as i64) ^ -((x & 1) as i64))
    }

    // A frame sent as a difference from `base`.
    fn frame_from(&mut self, base : u32) -> Option<u32> {
        u32::try_from((base as i64).checked_add(self.signed()?)?).ok()
    }

    // A frame sent with NEVER as 0.
    fn frame(&mut self) -> Option<u32> {
        let x = self.u32()?;
        if x == 0 {
            Some(NEVER)
        }
        else {
            Some(x - 1)
        }
    }

    fn u64_le(&mut self) -> Option<u64> {
        let bytes = self.take(8)?;
        let mut array = [0u8; 8];
        array.copy_from_slice(bytes);
        Some(u64::from_le_bytes(array))
    }

    fn input(&mut self) -> Option<PeerInput> {
        let packed = self.varint()?;
        if packed >> (3 * MAX_LOCAL_PLAYERS + 1) != 0 {
            return None;
        }

        let mut input = PeerInput::default();
        for slot in 0..MAX_LOCAL_PLAYERS {
            input.inputs[slot] = match (packed >> (3 * slot)) & 7 {
                0 => Input::None,
                1 => Input::Up,
                2 => Input::Left,
                3 => Input::Right,
                4 => Input::Down,
                INPUT_JOIN => {
                    input.join(slot, false);
                    Input::None
                }
                INPUT_JOIN_BOT => {
                    input.join(slot, true);
                    Input::None
                }
                _ => return None,
            };
        }

        if packed & EVENT_BIT != 0 {
            let kind = self.byte()?;
            let peer = self.peer()?;
            input.event = match kind {
                EVENT_ADD_PEER => Some(RosterEvent::AddPeer { peer, incarnation : self.u32()?, from_frame : self.u32()? }),
                EVENT_REMOVE_PEER => Some(RosterEvent::RemovePeer { peer, incarnation : self.u32()?, last_frame : self.u32()?, leave_frame : self.u32()? }),
                _ => return None,
            };
        }
        Some(input)
    }

    fn inputs(&mut self) -> Option<Vec<PeerInput>> {
        let count = self.varint()? as usize;
        // Every input takes at least a byte, which bounds the allocation for a corrupt count.
        if count > self.bytes.len() - self.at {
            return None;
        }
        let mut inputs = Vec::with_capacity(count);
        for _ in 0..count {
            inputs.push(self.input()?);
        }
        Some(inputs)
    }
}
