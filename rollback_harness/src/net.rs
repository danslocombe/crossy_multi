use crate::rng::Rng;
use crate::scenario::Scenario;

// Simulated wall time, in nanoseconds from the start of the run. (The game itself only counts frames; this is the
// real-world time the peers and the network live in.)
pub const NS_PER_MS : u64 = 1_000_000;

pub struct Packet {
    pub deliver_at : u64,
    // Send order, to break ties between packets arriving at the same time.
    pub seq : u64,
    pub from : usize,
    pub to : usize,
    pub bytes : Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct NetStats {
    pub sent : u64,
    pub bytes : u64,
    pub lost : u64,
    pub duplicated : u64,
    // Arrived at a peer that hadn't started yet.
    pub unheard : u64,
}

// A network between the peers: every message takes delay_ms plus up to jitter_ms one way (so later messages can
// overtake earlier ones), and is lost or duplicated at the scenario's rates, or lost in an outage or a cut link.
pub struct FakeNet {
    rng : Rng,
    seq : u64,
    in_flight : Vec<Packet>,
    pub stats : NetStats,
}

impl FakeNet {
    pub fn new(seed : u64) -> Self {
        Self {
            rng : Rng::new(seed),
            seq : 0,
            in_flight : Vec::new(),
            stats : NetStats::default(),
        }
    }

    pub fn send(&mut self, scenario : &Scenario, now : u64, from : usize, to : usize, bytes : Vec<u8>) {
        self.stats.sent += 1;
        self.stats.bytes += bytes.len() as u64;

        for outage in scenario.outages.iter() {
            let start = outage.at_ms as u64 * NS_PER_MS;
            if now >= start && now < start + outage.len_ms as u64 * NS_PER_MS {
                self.stats.lost += 1;
                return;
            }
        }
        for cut in scenario.cuts.iter() {
            let start = cut.at_ms as u64 * NS_PER_MS;
            if cut.from == from && cut.to == to && now >= start && now < start + cut.len_ms as u64 * NS_PER_MS {
                self.stats.lost += 1;
                return;
            }
        }

        if self.rng.unit() < scenario.loss {
            self.stats.lost += 1;
            return;
        }

        let mut copies = 1;
        if self.rng.unit() < scenario.duplicate {
            copies = 2;
            self.stats.duplicated += 1;
        }

        for _ in 0..copies {
            let jitter = (self.rng.unit() * scenario.jitter_ms as f64 * NS_PER_MS as f64) as u64;
            let deliver_at = now + scenario.delay_ms as u64 * NS_PER_MS + jitter;
            self.seq += 1;
            self.in_flight.push(Packet { deliver_at, seq : self.seq, from, to, bytes : bytes.clone() });
        }
    }

    // Takes the packets for `to` that have arrived by `now`, in the order they arrived. Ones that arrived before
    // `to` started are dropped.
    pub fn take_arrived(&mut self, to : usize, now : u64, started_at : u64, out : &mut Vec<Packet>) {
        let mut i = 0;
        while i < self.in_flight.len() {
            if self.in_flight[i].to == to && self.in_flight[i].deliver_at <= now {
                let packet = self.in_flight.swap_remove(i);
                if packet.deliver_at < started_at {
                    self.stats.unheard += 1;
                }
                else {
                    out.push(packet);
                }
            }
            else {
                i += 1;
            }
        }

        // Insertion sort by arrival: only a few packets arrive per update.
        for j in 1..out.len() {
            let mut k = j;
            while k > 0 && (out[k - 1].deliver_at, out[k - 1].seq) > (out[k].deliver_at, out[k].seq) {
                out.swap(k - 1, k);
                k -= 1;
            }
        }
    }
}
