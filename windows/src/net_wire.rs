// How a networked game's messages get to other machines and back, the game's (crossy_rollback) and the control
// messages (net_control.rs) alike: a UDP socket, or queues to peers in this process, with fake network conditions in
// between. One wire goes from joining (net_game::PendingJoin) to playing (NetGame) to leaving (PendingClose), so what's
// held back, the lag it was set to and its clock carry on.

use std::net::{SocketAddr, UdpSocket};

use crate::net_game::log_info;
use crate::net_loopback::Loopback;

const MS_PER_TICK: f32 = 1000.0 / 60.0;

// F3 steps through these one-way delays (jitter a quarter of the delay).
const LAG_PRESETS_MS: [u32; 5] = [0, 30, 60, 100, 150];

pub enum Link {
    Udp(UdpSocket),
    // The other peers are in this process; addresses are what each goes by.
    Loopback { loopback: Box<Loopback>, addresses: Vec<SocketAddr> },
}

pub struct Wire {
    link: Link,
    // Ticks so far: what everything sent over it is timed by.
    tick: u64,

    // Fake network conditions, both ways: every message sent or received is held delay_ms plus up to jitter_ms, or
    // lost (loss is a chance, 0 to 1). Set in one window, they're the whole link's: delay_ms is the one-way delay, the
    // round trip twice it. Until outage_until, everything both ways is lost.
    delay_ms: u32,
    jitter_ms: u32,
    loss: f32,
    outage_until: u64,
    // Messages held back: going out (send on tick, to, bytes) and coming in (deliver on tick, from, bytes).
    held: Vec<(u64, SocketAddr, Vec<u8>)>,
    held_in: Vec<(u64, SocketAddr, Vec<u8>)>,
    rng: u64,

    receive_buffer: Vec<u8>,
    pub sent_bytes: u64,
    pub sent_messages: u64,
}

impl Wire {
    // seed: for the fake conditions' dice.
    pub fn new(link: Link, seed: u64) -> Self {
        Self {
            link,
            tick: 0,
            delay_ms: 0,
            jitter_ms: 0,
            loss: 0.0,
            outage_until: 0,
            held: Vec::new(),
            held_in: Vec::new(),
            rng: 0x9e37_79b9_7f4a_7c15 ^ seed,
            receive_buffer: vec![0; 64 * 1024],
            sent_bytes: 0,
            sent_messages: 0,
        }
    }

    // Bound, and non-blocking. Port 0 is any free one.
    pub fn bind(address: SocketAddr) -> Result<UdpSocket, String> {
        let socket = match UdpSocket::bind(address) {
            Ok(socket) => socket,
            Err(e) => return Err(format!("couldn't listen on {}: {}", address, e)),
        };
        match socket.set_nonblocking(true) {
            Ok(()) => Ok(socket),
            Err(e) => Err(format!("couldn't make the socket non-blocking: {}", e)),
        }
    }

    pub fn now(&self) -> u64 {
        self.tick
    }

    pub fn is_loopback(&self) -> bool {
        matches!(self.link, Link::Loopback { .. })
    }

    // The port it listens on, if it's a socket.
    pub fn local_port(&self) -> Option<u16> {
        match &self.link {
            Link::Udp(socket) => match socket.local_addr() {
                Ok(address) => Some(address.port()),
                Err(_) => None,
            },
            Link::Loopback { .. } => None,
        }
    }

    // A tick: what's arrived by now, as (from, bytes). Then take it in, send, and flush.
    pub fn receive(&mut self, arrived: &mut Vec<(SocketAddr, Vec<u8>)>) {
        self.tick += 1;

        let mut came_in: Vec<(SocketAddr, Vec<u8>)> = Vec::new();
        match &mut self.link {
            Link::Loopback { loopback, addresses } => {
                let mut from_peers = Vec::new();
                loopback.take_arrived(&mut from_peers);
                for (peer, bytes) in from_peers {
                    came_in.push((addresses[peer], bytes));
                }
            }
            Link::Udp(socket) => {
                loop {
                    match socket.recv_from(&mut self.receive_buffer) {
                        Ok((len, from)) => came_in.push((from, self.receive_buffer[..len].to_vec())),
                        // Windows reports a send to a port nobody's listening on (a window not started yet) on the
                        // next receive. Nothing to do.
                        Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => continue,
                        Err(e) => {
                            if e.kind() != std::io::ErrorKind::WouldBlock {
                                log_info(&format!("net: receive failed: {}", e));
                            }
                            break;
                        }
                    }
                }
            }
        }

        for (from, bytes) in came_in {
            if let Some(delay_ticks) = self.roll_conditions() {
                if delay_ticks == 0 {
                    arrived.push((from, bytes));
                }
                else {
                    self.held_in.push((self.tick + delay_ticks, from, bytes));
                }
            }
        }

        let mut i = 0;
        while i < self.held_in.len() {
            if self.held_in[i].0 <= self.tick {
                let (_, from, bytes) = self.held_in.remove(i);
                arrived.push((from, bytes));
            }
            else {
                i += 1;
            }
        }
    }

    pub fn send(&mut self, to: SocketAddr, bytes: Vec<u8>) {
        if let Some(delay_ticks) = self.roll_conditions() {
            if delay_ticks == 0 {
                self.send_now(to, &bytes);
            }
            else {
                self.held.push((self.tick + delay_ticks, to, bytes));
            }
        }
    }

    // The end of a tick: what's been held long enough goes. The peers in this process update straight after, each tick.
    pub fn flush(&mut self) {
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
        if let Link::Loopback { loopback, .. } = &mut self.link {
            loopback.tick();
        }
    }

    fn send_now(&mut self, to: SocketAddr, bytes: &[u8]) {
        self.sent_messages += 1;
        self.sent_bytes += bytes.len() as u64;
        match &mut self.link {
            // A machine that isn't there just doesn't get it (what matters is resent until it's acknowledged).
            Link::Udp(socket) => {
                let _ = socket.send_to(bytes, to);
            }
            Link::Loopback { loopback, addresses } => {
                for p in 0..addresses.len() {
                    if addresses[p] == to {
                        loopback.send(p, bytes);
                        break;
                    }
                }
            }
        }
    }

    // How many ticks a message is held for, or None if it's lost.
    fn roll_conditions(&mut self) -> Option<u64> {
        if self.tick < self.outage_until {
            return None;
        }
        if self.loss > 0.0 && self.next_unit() < self.loss {
            return None;
        }
        let mut delay_ms = self.delay_ms as f32;
        if self.jitter_ms > 0 {
            delay_ms += self.next_unit() * self.jitter_ms as f32;
        }
        Some((delay_ms / MS_PER_TICK).round() as u64)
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
        let Link::Loopback { loopback, .. } = &mut self.link else {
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

    // For the status line at the top of the window, if there's anything to say.
    pub fn overlay_text(&self) -> String {
        let mut text = String::new();
        if self.delay_ms > 0 || self.jitter_ms > 0 || self.loss > 0.0 {
            text.push_str(&format!(" | lag {}+{}ms", self.delay_ms, self.jitter_ms));
            if self.loss > 0.0 {
                text.push_str(&format!(" {:.0}%", self.loss * 100.0));
            }
        }
        if self.tick < self.outage_until {
            text.push_str(&format!(" | OUTAGE {:.1}s", (self.outage_until - self.tick) as f32 / 60.0));
        }
        text
    }
}
