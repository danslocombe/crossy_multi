use super::*;
use crossy_multi_core::crossy_ruleset::GameConfig;
use crossy_multi_core::{GameState, Join};
use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;

// A host and a guest that has joined it, over UDP on this machine.
fn host_and_guest() -> (NetGame, NetGame) {
    let host_socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    host_socket.set_nonblocking(true).unwrap();
    let host_addr = host_socket.local_addr().unwrap();
    let mut host = NetGame::start_host(host_socket, GameState::new(GameConfig::default()), 1234);

    let guest_socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    guest_socket.set_nonblocking(true).unwrap();
    let mut pending = Some(PendingJoin::new(guest_socket, host_addr));
    let mut guest : Option<NetGame> = None;

    for _ in 0..1000 {
        host.tick(&PlayerInputs::default());
        if let Some(p) = pending.as_mut() {
            if let Err(e) = p.tick() {
                panic!("join failed: {}", e);
            }
            if p.is_joined() {
                let p = pending.take().unwrap();
                guest = Some(p.into_net().unwrap());
            }
        }
        if let Some(g) = guest.as_mut() {
            g.tick(&PlayerInputs::default());
        }

        let host_joined = host.peer.session.lives()[1].is_present() && !host.peer.session.lives()[1].is_removed();
        let guest_joined = match guest.as_ref() {
            Some(g) => g.peer.session.is_joined() && g.peer.session.lives()[0].is_present(),
            None => false,
        };
        if host_joined && guest_joined {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    (host, guest.expect("guest never joined"))
}

#[test]
fn runtime_host_join_and_leave() {
    let (mut host, mut guest) = host_and_guest();
    assert!(host.peer.session.lives()[1].is_present(), "host never saw peer 1");
    assert!(!host.peer.session.lives()[1].is_removed());
    assert_eq!(host.peer.session.lives()[1].incarnation, 1);
    assert_eq!(guest.local_peer, 1);
    assert_eq!(guest.peer_count(), MAX_PEERS);
    assert!(guest.peer.session.lives()[0].is_present());

    for _ in 0..60 {
        host.tick(&PlayerInputs::default());
        guest.tick(&PlayerInputs::default());
        std::thread::sleep(Duration::from_millis(1));
    }

    let player = crossy_rollback::player_id(PeerId(1), 0);
    let mut guest_inputs = PlayerInputs::default();
    guest_inputs.joins.push(Join { player, bot : false });
    for _ in 0..200 {
        guest.tick(&guest_inputs);
        guest_inputs = PlayerInputs::default();
        host.tick(&PlayerInputs::default());
        if host.committed().get_player(player).is_some() && guest.committed().get_player(player).is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(host.committed().get_player(player).is_some(), "host never saw guest player join");
    assert!(guest.committed().get_player(player).is_some(), "guest never saw its player join");

    let mut closing = PendingClose::from_net(guest);
    for _ in 0..300 {
        host.tick(&PlayerInputs::default());
        if host.peer.session.lives()[1].is_removed() {
            break;
        }
        let _ = closing.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(host.peer.session.lives()[1].is_removed(), "leave did not remove peer 1");
}

// The host leaving ends the game for its guests at once, not after the disconnect timeout.
#[test]
fn the_host_leaving_closes_the_session() {
    let (mut host, mut guest) = host_and_guest();
    for _ in 0..30 {
        host.tick(&PlayerInputs::default());
        guest.tick(&PlayerInputs::default());
        std::thread::sleep(Duration::from_millis(1));
    }

    let mut closing = PendingClose::from_net(host);
    for _ in 0..30 {
        assert!(!closing.tick(), "gave up before the guest answered");
    }
    let mut ticks = 0;
    let mut done = false;
    while ticks < 100 && !(guest.is_closed() && done) {
        guest.tick(&PlayerInputs::default());
        done = done || closing.tick();
        ticks += 1;
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(guest.is_closed(), "the guest wasn't told");
    assert!(done, "the host never heard that the guest knew");
    assert!(!guest.peer.session.is_removed());
}

// A machine of a networked game over UDP on this PC, from asking to join to having said goodbye.
enum Machine {
    Joining(PendingJoin),
    Playing(NetGame),
    Leaving(PendingClose),
    // Not playing: it left, or this is why it couldn't join.
    Done(String),
}

impl Machine {
    fn tick(&mut self) {
        let machine = std::mem::replace(self, Machine::Done("left".to_owned()));
        *self = match machine {
            Machine::Joining(mut pending) => match pending.tick() {
                Err(e) => Machine::Done(e),
                Ok(()) if pending.is_joined() => Machine::Playing(pending.into_net().unwrap()),
                Ok(()) => Machine::Joining(pending),
            },
            Machine::Playing(mut net) => {
                net.tick(&PlayerInputs::default());
                Machine::Playing(net)
            }
            Machine::Leaving(mut pending) => {
                if pending.tick() { Machine::Done("left".to_owned()) } else { Machine::Leaving(pending) }
            }
            done => done,
        };
    }

    fn leave(&mut self) {
        let machine = std::mem::replace(self, Machine::Done("left".to_owned()));
        *self = match machine {
            Machine::Joining(pending) => Machine::Leaving(pending.cancel()),
            Machine::Playing(net) => Machine::Leaving(PendingClose::from_net(net)),
            other => other,
        };
    }

    fn net(&self) -> &NetGame {
        match self {
            Machine::Playing(net) => net,
            Machine::Joining(_) => panic!("still joining"),
            Machine::Leaving(_) => panic!("leaving"),
            Machine::Done(why) => panic!("done: {}", why),
        }
    }

    fn is_playing(&self) -> bool {
        matches!(self, Machine::Playing(_))
    }

    fn is_done(&self) -> bool {
        matches!(self, Machine::Done(_))
    }
}

// machines[0] is the host. The guests' links have the fake conditions, so a guest's to the host is that slow one way,
// and to another guest twice it.
struct Party {
    host_addr: SocketAddr,
    machines: Vec<Machine>,
    lag: (u32, u32, f32),
    // The most updates in a row the host's been held up.
    longest_stall: u32,
}

impl Party {
    fn new(lag: (u32, u32, f32)) -> Self {
        let socket = Wire::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let host_addr = socket.local_addr().unwrap();
        // From part way into a game, as a promoted one is.
        let mut state = GameState::new(GameConfig::default());
        state.frame_id = 777;
        let host = NetGame::start_host(socket, state, 1234);
        Self { host_addr, machines: vec![Machine::Playing(host)], lag, longest_stall: 0 }
    }

    // Another machine asks to join. Which it is.
    fn ask(&mut self) -> usize {
        let socket = Wire::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let mut pending = PendingJoin::new(socket, self.host_addr);
        // Machines' dice differ. (The first request's gone already.)
        for _ in 0..self.machines.len() * 7 {
            pending.wire.send(self.host_addr, Vec::new());
        }
        pending.wire.set_lag(self.lag.0, self.lag.1, self.lag.2);
        self.machines.push(Machine::Joining(pending));
        self.machines.len() - 1
    }

    fn join(&mut self) -> usize {
        let m = self.ask();
        let mut ticks = 0;
        while !self.machines[m].is_playing() {
            self.tick(1);
            ticks += 1;
            assert!(ticks < 600 && !self.machines[m].is_done(), "couldn't join");
        }
        m
    }

    fn tick(&mut self, ticks: u32) {
        for _ in 0..ticks {
            for machine in self.machines.iter_mut() {
                machine.tick();
            }
            if let Machine::Playing(host) = &self.machines[0] {
                self.longest_stall = self.longest_stall.max(host.stalled_updates);
            }
        }
    }

    // Everyone playing is in one game with everyone else playing, and nobody else, and it's going on.
    fn check(&mut self) {
        // Long enough for whoever's coming or going to have.
        self.tick(120);
        let mut playing = Vec::new();
        for machine in self.machines.iter() {
            if let Machine::Playing(net) = machine {
                assert!(!net.is_closed() && !net.peer.session.is_removed(), "peer {} is out", net.local_peer);
                playing.push(net.local_peer);
            }
        }
        let mut before = Vec::new();
        for machine in self.machines.iter() {
            if let Machine::Playing(net) = machine {
                for p in 0..MAX_PEERS {
                    let life = net.peer.session.lives()[p];
                    let present = life.is_present() && !life.is_removed();
                    assert_eq!(present, playing.contains(&p), "peer {}'s view of peer {}", net.local_peer, p);
                    if present && p != net.local_peer {
                        assert!(net.peer.session.heard_from(PeerId(p as u8)), "peer {} hasn't heard from peer {}", net.local_peer, p);
                    }
                }
                before.push(net.peer.session.confirmed_frame());
            }
        }
        self.tick(120);
        let mut i = 0;
        for machine in self.machines.iter() {
            if let Machine::Playing(net) = machine {
                // (The worst links here are past what the prediction window hides: the game runs at under half speed.)
                assert!(net.peer.session.confirmed_frame() > before[i] + 30, "peer {}'s game is stuck", net.local_peer);
                assert_eq!(net.peer.session.stats.desyncs, 0);
                i += 1;
            }
        }
        // The host has nothing left over: a slot for each guest, and none waiting to be filled or emptied.
        if let Machine::Playing(host) = &self.machines[0] {
            for p in 1..MAX_PEERS {
                assert_eq!(host.joins[p].is_some(), playing.contains(&p), "slot {}", p);
                assert_eq!(host.endpoints[p].is_some(), playing.contains(&p), "slot {}", p);
            }
            assert!(host.leaving.is_empty());
        }
    }
}

// (delay ms, up to this much more, chance of losing each message)
const LINKS: [(u32, u32, f32); 4] = [(0, 0, 0.0), (60, 20, 0.03), (100, 100, 0.1), (30, 150, 0.3)];

// The disconnect timeout holds everyone up for 5 seconds (300). Coming and going shouldn't, on any link.
const SHORT_STALL: u32 = 120;

#[test]
fn machines_come_and_go_on_any_link() {
    for lag in LINKS {
        let mut party = Party::new(lag);
        let a = party.join();
        assert_eq!(party.machines[a].net().local_peer, 1, "{:?}", lag);
        party.check();
        let b = party.join();
        assert_eq!(party.machines[b].net().local_peer, 2, "{:?}", lag);
        party.check();

        // The first goes; the others play on, and its slot's the next machine's.
        party.machines[a].leave();
        party.check();
        assert!(party.machines[a].is_done(), "{:?}", lag);
        let c = party.join();
        assert_eq!(party.machines[c].net().local_peer, 1, "{:?}", lag);
        assert_eq!(party.machines[c].net().peer.session.config.local_incarnation, 2, "{:?}", lag);
        party.check();

        // Everyone goes, and the host's on its own again; and someone else can come.
        party.machines[b].leave();
        party.machines[c].leave();
        party.check();
        party.join();
        party.check();
        assert!(party.longest_stall < SHORT_STALL, "{:?}: held up for {} updates", lag, party.longest_stall);
    }
}

#[test]
fn machines_joining_at_once_get_their_own_slots() {
    for lag in LINKS {
        let mut party = Party::new(lag);
        for _ in 1..MAX_PEERS {
            party.ask();
        }
        party.tick(600);
        party.check();
        for m in 1..MAX_PEERS {
            assert!(party.machines[m].is_playing(), "{:?}: machine {} isn't in", lag, m);
        }
        assert!(party.longest_stall < SHORT_STALL, "{:?}: held up for {} updates", lag, party.longest_stall);
    }
}

#[test]
fn a_full_game_turns_machines_away_until_someone_goes() {
    let mut party = Party::new(LINKS[1]);
    for _ in 1..MAX_PEERS {
        party.join();
    }
    let late = party.ask();
    party.tick(120);
    match &party.machines[late] {
        Machine::Done(why) => assert!(why.contains("full"), "{}", why),
        _ => panic!("let into a full game"),
    }
    party.check();

    party.machines[2].leave();
    party.tick(120);
    let m = party.join();
    assert_eq!(party.machines[m].net().local_peer, 2);
    party.check();
}

// Given up on at every point of joining: nobody waits for a machine that isn't coming.
#[test]
fn a_join_given_up_on_leaves_nothing_behind() {
    for lag in [LINKS[0], LINKS[1]] {
        let mut ticks = 0;
        while ticks < 80 {
            let mut party = Party::new(lag);
            let m = party.ask();
            party.tick(ticks);
            party.machines[m].leave();
            // A slot it was given but never said hello for is kept for it a while, holding nobody up.
            party.tick(HOST_JOIN_TIMEOUT_TICKS as u32);
            assert!(party.longest_stall < SHORT_STALL, "{:?}, given up after {}: held up for {} updates", lag, ticks, party.longest_stall);
            party.check();
            ticks += 3;
        }
    }
}

#[test]
fn the_host_going_ends_it_for_everyone_on_any_link() {
    for lag in LINKS {
        let mut party = Party::new(lag);
        party.join();
        party.join();
        party.check();
        party.machines[0].leave();
        let mut ticks = 0;
        while !(party.machines[1].net().is_closed() && party.machines[2].net().is_closed()) {
            party.tick(1);
            ticks += 1;
            assert!(ticks < 200, "{:?}: not told", lag);
        }
        // And the host stops saying so once they've answered.
        party.tick(120);
        assert!(party.machines[0].is_done(), "{:?}", lag);
    }
}

#[test]
fn a_machine_that_vanishes_is_removed_and_its_slot_reused() {
    let mut party = Party::new(LINKS[1]);
    let a = party.join();
    party.join();
    party.check();
    // Unplugged: no goodbye.
    party.machines[a] = Machine::Done("gone".to_owned());
    party.tick(400);
    party.check();
    let m = party.join();
    assert_eq!(party.machines[m].net().local_peer, 1);
    party.check();
}

#[test]
fn joining_nobody_gives_up() {
    // A port nobody's on.
    let nobody = Wire::bind("127.0.0.1:0".parse().unwrap()).unwrap().local_addr().unwrap();
    let mut machine = Machine::Joining(PendingJoin::new(Wire::bind("127.0.0.1:0".parse().unwrap()).unwrap(), nobody));
    for _ in 0..JOIN_HANDSHAKE_TIMEOUT_TICKS {
        machine.tick();
    }
    assert!(machine.is_done());
}

// Only the host says who's where and when it's over, and only a machine itself that it's leaving.
#[test]
fn strangers_and_guests_cannot_end_the_game() {
    let mut party = Party::new(LINKS[0]);
    let a = party.join();
    let b = party.join();
    party.check();

    let mut stranger = Wire::new(Link::Udp(Wire::bind("127.0.0.1:0".parse().unwrap()).unwrap()), 0);
    let mut control = ControlState::new();
    let a_addr = party.machines[0].net().endpoints[party.machines[a].net().local_peer].unwrap();
    let host_addr = party.host_addr;
    control.send(&mut stranger, a_addr, &ControlMessage::SessionClosed { reason : "ha".to_owned() });
    control.send(&mut stranger, a_addr, &ControlMessage::PeerTable { revision : 1000, peers : Vec::new() });
    control.send(&mut stranger, host_addr, &ControlMessage::Leave { peer_id : 1, incarnation : 1 });
    // Another guest is no better.
    if let Machine::Playing(net) = &mut party.machines[b] {
        net.send_control(a_addr, &ControlMessage::SessionClosed { reason : "ha".to_owned() });
        net.send_control(host_addr, &ControlMessage::Leave { peer_id : 1, incarnation : 1 });
    }
    party.check();
}
