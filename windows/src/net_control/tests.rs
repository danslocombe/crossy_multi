use super::*;

fn round_trip(message : &ControlMessage) {
    let mut bytes = Vec::new();
    encode_frame(42, message, &mut bytes);
    let (seq, decoded) = decode_frame(&bytes).unwrap();
    assert_eq!(seq, 42);
    assert_eq!(decoded, *message);
}

#[test]
fn control_messages_round_trip() {
    let endpoint = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 7000);
    let profile = SessionProfile {
        peer_count : 4,
        max_prediction : 8,
        input_delay : 0,
        checksum_interval : 16,
        history : 72,
        time_sync : true,
        disconnect_timeout : 300,
    };
    round_trip(&ControlMessage::Ack { ack_seq : 7 });
    round_trip(&ControlMessage::JoinRequest { protocol_version : 4, nonce : 123 });
    round_trip(&ControlMessage::JoinAccept {
        nonce : 123,
        peer_id : 1,
        incarnation : 2,
        seed : 0xdead_beef,
        profile,
        revision : 5,
        peers : vec![(0, endpoint), (1, endpoint)],
    });
    round_trip(&ControlMessage::JoinReject { nonce : 123, reason : "full".to_owned() });
    round_trip(&ControlMessage::PeerTable { revision : 9, peers : vec![(0, endpoint)] });
    round_trip(&ControlMessage::Leave { peer_id : 1, incarnation : 2 });
    round_trip(&ControlMessage::SessionClosed { reason : "host left".to_owned() });
}

#[test]
fn bad_control_bytes_are_rejected() {
    let mut bytes = Vec::new();
    encode_frame(1, &ControlMessage::JoinRequest { protocol_version : 4, nonce : 5 }, &mut bytes);
    for len in 0..bytes.len() {
        assert_eq!(decode_frame(&bytes[..len]), None);
    }
    let mut extra = bytes.clone();
    extra.push(0);
    assert_eq!(decode_frame(&extra), None);
    let mut bad_version = bytes.clone();
    bad_version[1] = bad_version[1].wrapping_add(1);
    assert_eq!(decode_frame(&bad_version), None);
}

fn wire() -> (Wire, SocketAddr) {
    let socket = Wire::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let address = socket.local_addr().unwrap();
    (Wire::new(crate::net_wire::Link::Udp(socket), 0), address)
}

#[test]
fn send_acks_and_clears_pending() {
    let (mut a, a_addr) = wire();
    let (mut b, b_addr) = wire();
    let mut ca = ControlState::new();
    let mut cb = ControlState::new();
    ca.send(&mut a, b_addr, &ControlMessage::Leave { peer_id : 1, incarnation : 2 });

    let mut arrived = Vec::new();
    b.receive(&mut arrived);
    let (from, bytes) = arrived.pop().unwrap();
    assert_eq!(from, a_addr);
    assert_eq!(cb.receive(&mut b, from, &bytes), Some(ControlMessage::Leave { peer_id : 1, incarnation : 2 }));

    a.receive(&mut arrived);
    let (from, bytes) = arrived.pop().unwrap();
    assert_eq!(from, b_addr);
    assert_eq!(ca.receive(&mut a, from, &bytes), None);
    assert!(ca.pending.is_empty());
}
