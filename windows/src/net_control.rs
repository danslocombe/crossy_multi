// Control messages for runtime networked sessions (host/join/leave/roster), separate from rollback
// Message frames. They travel over the same UDP socket, prefixed with TAG so they cannot be confused with
// rollback messages (which start with rollback MESSAGE_VERSION). Every control message is acknowledged and
// resent until acked (or timed out): UDP is lossy, and a lost Leave/SessionClosed otherwise falls back to the
// 5 second coordinator timeout.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};

use crossy_rollback::{PeerId, SessionConfig, MAX_PEERS};

pub const TAG : u8 = 0xe0;
const CONTROL_VERSION : u8 = 1;
const RESEND_TICKS : u64 = 10;
const PENDING_TIMEOUT_TICKS : u64 = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionProfile {
    pub peer_count : u8,
    pub max_prediction : u32,
    pub input_delay : u32,
    pub checksum_interval : u32,
    pub history : u32,
    pub time_sync : bool,
    pub disconnect_timeout : u32,
}

impl SessionProfile {
    pub fn from_config(config : &SessionConfig) -> Self {
        Self {
            peer_count : config.peer_count as u8,
            max_prediction : config.max_prediction,
            input_delay : config.input_delay,
            checksum_interval : config.checksum_interval,
            history : config.history,
            time_sync : config.time_sync,
            disconnect_timeout : config.disconnect_timeout,
        }
    }

    pub fn config(&self, local_peer : PeerId, local_incarnation : u32) -> SessionConfig {
        let mut config = SessionConfig::new(local_peer, self.peer_count as usize);
        config.local_incarnation = local_incarnation;
        config.max_prediction = self.max_prediction;
        config.input_delay = self.input_delay;
        config.checksum_interval = self.checksum_interval;
        config.history = self.history;
        config.time_sync = self.time_sync;
        config.disconnect_timeout = self.disconnect_timeout;
        config
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlMessage {
    JoinRequest { protocol_version : u8, nonce : u32 },
    JoinAccept {
        nonce : u32,
        peer_id : u8,
        incarnation : u32,
        seed : u32,
        profile : SessionProfile,
        peers : Vec<(u8, SocketAddr)>,
    },
    JoinReject { nonce : u32, reason : String },
    PeerTable { revision : u32, peers : Vec<(u8, SocketAddr)> },
    Leave { peer_id : u8, incarnation : u32 },
    SessionClosed { reason : String },
    // Internal to ControlState, never returned to callers.
    Ack { ack_seq : u32 },
}

struct PendingControl {
    seq : u32,
    to : SocketAddr,
    bytes : Vec<u8>,
    created : u64,
    next_send : u64,
}

pub struct ControlReceived {
    pub message : Option<ControlMessage>,
    pub ack : Option<u32>,
}

pub fn send_ack(socket : &UdpSocket, to : SocketAddr, seq : u32) {
    let mut frame = Vec::new();
    encode_frame(0, &ControlMessage::Ack { ack_seq : seq }, &mut frame);
    let _ = socket.send_to(&frame, to);
}

pub struct ControlState {
    next_seq : u32,
    time : u64,
    pending : Vec<PendingControl>,
}

impl ControlState {
    pub fn new() -> Self {
        Self {
            next_seq : 1,
            time : 0,
            pending : Vec::new(),
        }
    }

    pub fn tick(&mut self, socket : &UdpSocket, now : u64) {
        self.time = now;
        let mut i = 0;
        while i < self.pending.len() {
            if now >= self.pending[i].created + PENDING_TIMEOUT_TICKS {
                self.pending.remove(i);
                continue;
            }
            if now >= self.pending[i].next_send {
                let _ = socket.send_to(&self.pending[i].bytes, self.pending[i].to);
                self.pending[i].next_send = now + RESEND_TICKS;
            }
            i += 1;
        }
    }

    pub fn send(&mut self, socket : &UdpSocket, to : SocketAddr, message : &ControlMessage) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        if self.next_seq == 0 {
            self.next_seq = 1;
        }
        let mut bytes = Vec::new();
        encode_frame(seq, message, &mut bytes);
        let _ = socket.send_to(&bytes, to);
        self.pending.push(PendingControl {
            seq,
            to,
            bytes,
            created : self.time,
            next_send : self.time + RESEND_TICKS,
        });
    }

    // A datagram from `from`: ControlAck updates pending and returns no message; other messages need an Ack
    // (send_ack) and are returned.
    pub fn receive(&mut self, from : SocketAddr, bytes : &[u8]) -> ControlReceived {
        let Some((seq, message)) = decode_frame(bytes) else {
            return ControlReceived { message : None, ack : None };
        };
        match message {
            ControlMessage::Ack { ack_seq } => {
                let mut i = 0;
                while i < self.pending.len() {
                    if self.pending[i].to == from && self.pending[i].seq == ack_seq {
                        self.pending.remove(i);
                    }
                    else {
                        i += 1;
                    }
                }
                ControlReceived { message : None, ack : None }
            }
            _ => ControlReceived { message : Some(message), ack : Some(seq) },
        }
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    // Stops resending messages to an endpoint that is gone.
    pub fn forget_endpoint(&mut self, endpoint : SocketAddr) {
        let mut i = 0;
        while i < self.pending.len() {
            if self.pending[i].to == endpoint {
                self.pending.remove(i);
            }
            else {
                i += 1;
            }
        }
    }
}

fn encode_frame(seq : u32, message : &ControlMessage, out : &mut Vec<u8>) {
    out.push(TAG);
    out.push(CONTROL_VERSION);
    write_u32(out, seq);
    match message {
        ControlMessage::Ack { ack_seq } => {
            out.push(0);
            write_u32(out, *ack_seq);
        }
        ControlMessage::JoinRequest { protocol_version, nonce } => {
            out.push(1);
            out.push(*protocol_version);
            write_u32(out, *nonce);
        }
        ControlMessage::JoinAccept { nonce, peer_id, incarnation, seed, profile, peers } => {
            out.push(2);
            write_u32(out, *nonce);
            out.push(*peer_id);
            write_u32(out, *incarnation);
            write_u32(out, *seed);
            out.push(profile.peer_count);
            write_u32(out, profile.max_prediction);
            write_u32(out, profile.input_delay);
            write_u32(out, profile.checksum_interval);
            write_u32(out, profile.history);
            out.push(if profile.time_sync { 1 } else { 0 });
            write_u32(out, profile.disconnect_timeout);
            write_peers(out, peers);
        }
        ControlMessage::JoinReject { nonce, reason } => {
            out.push(3);
            write_u32(out, *nonce);
            write_string(out, reason);
        }
        ControlMessage::PeerTable { revision, peers } => {
            out.push(4);
            write_u32(out, *revision);
            write_peers(out, peers);
        }
        ControlMessage::Leave { peer_id, incarnation } => {
            out.push(5);
            out.push(*peer_id);
            write_u32(out, *incarnation);
        }
        ControlMessage::SessionClosed { reason } => {
            out.push(6);
            write_string(out, reason);
        }
    }
}

fn decode_frame(bytes : &[u8]) -> Option<(u32, ControlMessage)> {
    let mut r = Reader { bytes, at : 0 };
    if r.byte()? != TAG || r.byte()? != CONTROL_VERSION {
        return None;
    }
    let seq = r.u32()?;
    let kind = r.byte()?;
    let message = match kind {
        0 => ControlMessage::Ack { ack_seq : r.u32()? },
        1 => ControlMessage::JoinRequest { protocol_version : r.byte()?, nonce : r.u32()? },
        2 => {
            let nonce = r.u32()?;
            let peer_id = r.byte()?;
            let incarnation = r.u32()?;
            let seed = r.u32()?;
            let profile = SessionProfile {
                peer_count : r.byte()?,
                max_prediction : r.u32()?,
                input_delay : r.u32()?,
                checksum_interval : r.u32()?,
                history : r.u32()?,
                time_sync : r.byte()? != 0,
                disconnect_timeout : r.u32()?,
            };
            if profile.peer_count as usize > MAX_PEERS || profile.peer_count == 0 {
                return None;
            }
            let peers = r.peers()?;
            ControlMessage::JoinAccept { nonce, peer_id, incarnation, seed, profile, peers }
        }
        3 => ControlMessage::JoinReject { nonce : r.u32()?, reason : r.string()? },
        4 => ControlMessage::PeerTable { revision : r.u32()?, peers : r.peers()? },
        5 => ControlMessage::Leave { peer_id : r.byte()?, incarnation : r.u32()? },
        6 => ControlMessage::SessionClosed { reason : r.string()? },
        _ => return None,
    };
    if r.at != bytes.len() {
        return None;
    }
    Some((seq, message))
}

fn write_u32(out : &mut Vec<u8>, value : u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_string(out : &mut Vec<u8>, value : &str) {
    let bytes = value.as_bytes();
    let len = bytes.len().min(u16::MAX as usize) as u16;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&bytes[..len as usize]);
}

fn write_peers(out : &mut Vec<u8>, peers : &[(u8, SocketAddr)]) {
    out.push(peers.len().min(MAX_PEERS) as u8);
    for (peer, endpoint) in peers.iter().take(MAX_PEERS) {
        out.push(*peer);
        write_endpoint(out, *endpoint);
    }
}

fn write_endpoint(out : &mut Vec<u8>, endpoint : SocketAddr) {
    match endpoint.ip() {
        IpAddr::V4(ip) => {
            out.push(4);
            out.extend_from_slice(&ip.octets());
        }
        IpAddr::V6(ip) => {
            out.push(6);
            out.extend_from_slice(&ip.octets());
        }
    }
    out.extend_from_slice(&endpoint.port().to_le_bytes());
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

    fn u16(&mut self) -> Option<u16> {
        let bytes = self.take(2)?;
        Some(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        let bytes = self.take(4)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn string(&mut self) -> Option<String> {
        let len = self.u16()? as usize;
        let bytes = self.take(len)?;
        String::from_utf8(bytes.to_vec()).ok()
    }

    fn endpoint(&mut self) -> Option<SocketAddr> {
        let kind = self.byte()?;
        let ip = match kind {
            4 => {
                let bytes = self.take(4)?;
                IpAddr::V4(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]))
            }
            6 => {
                let bytes = self.take(16)?;
                let mut octets = [0u8; 16];
                octets.copy_from_slice(bytes);
                IpAddr::V6(Ipv6Addr::from(octets))
            }
            _ => return None,
        };
        let port = self.u16()?;
        Some(SocketAddr::new(ip, port))
    }

    fn peers(&mut self) -> Option<Vec<(u8, SocketAddr)>> {
        let count = self.byte()? as usize;
        if count > MAX_PEERS {
            return None;
        }
        let mut peers = Vec::with_capacity(count);
        for _ in 0..count {
            let peer = self.byte()?;
            if peer as usize >= MAX_PEERS {
                return None;
            }
            let endpoint = self.endpoint()?;
            peers.push((peer, endpoint));
        }
        Some(peers)
    }
}

#[cfg(test)]
mod tests;
