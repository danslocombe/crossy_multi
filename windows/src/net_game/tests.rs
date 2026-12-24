use super::*;
use crossy_multi_core::crossy_ruleset::GameConfig;
use crossy_multi_core::{GameState, Join};
use std::net::UdpSocket;
use std::time::Duration;

// A host and a guest that has joined it, over UDP on this machine.
fn host_and_guest() -> (NetGame, NetGame) {
    let host_socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    host_socket.set_nonblocking(true).unwrap();
    let host_addr = host_socket.local_addr().unwrap();
    let mut host = NetGame::start_host(host_socket, host_addr, GameState::new(GameConfig::default()), 1234);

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

    let mut closing = PendingClose::from_net(guest).unwrap();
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

    // However long the game's been going, the goodbye's resent until it's answered.
    host.tick += 100_000;
    host.tick(&PlayerInputs::default());
    let mut closing = PendingClose::from_net(host).unwrap();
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
