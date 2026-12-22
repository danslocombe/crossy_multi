use super::*;
use crossy_multi_core::crossy_ruleset::GameConfig;
use crossy_multi_core::sim::Sim;
use crossy_multi_core::{CoordPos, PlayerId, Pos};
use crate::input::{player_id, player_inputs};

const SEED : u32 = 1234;

// The founders' players (each peer's first `players` slots) on the start line, going straight into a round.
fn start_state(players : usize, founders : usize) -> GameState {
    let mut config = GameConfig::default();
    config.bypass_lobby = true;
    let mut state = GameState::new(config);
    let mut x = 6;
    for peer in 0..founders {
        for slot in 0..players {
            state = state.add_player(player_id(PeerId(peer as u8), slot), Pos::Coord(CoordPos::new(x, 12)));
            x += 2;
        }
    }
    state
}

fn sim(state : GameState) -> Sim {
    Sim::new(state, Map::exact_seed(SEED))
}

fn hash(a : u32, b : u32, c : u32) -> u32 {
    let mut h = a.wrapping_mul(0x9e37_79b9) ^ b.wrapping_mul(0x85eb_ca6b) ^ c.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h
}

// A press every so often, mostly up, different for each peer and slot.
fn scripted_input(peer : usize, players : usize, update : u32) -> PeerInput {
    let mut input = PeerInput::default();
    for slot in 0..players {
        let h = hash(peer as u32, slot as u32, update);
        if h % 9 == 0 {
            input.inputs[slot] = match (h >> 8) % 6 {
                0 => Input::Left,
                1 => Input::Right,
                2 => Input::Down,
                _ => Input::Up,
            };
        }
    }
    input
}

// How a test run goes: which peers start in the session, when the others join, and when any stop (for good).
struct Plan {
    peers : usize,
    players : usize,
    founders : usize,
    // A message sent on step s arrives before step s + delay (1: the next step).
    delay : u32,
    steps : u32,
    time_sync : bool,
    // joins[p]: the step peer p starts joining (founders: 0). stops[p]: the step it stops running (never: u32::MAX).
    joins : Vec<u32>,
    stops : Vec<u32>,
    // A removed peer can rejoin the same slot at rejoins[p] with return_incarnations[p].
    rejoins : Vec<u32>,
    return_incarnations : Vec<u32>,
    // Advance the start state to this frame before creating sessions.
    start_frame : u32,
    // The coordinator calls request_remove(peer) at this step.
    prompt_remove : Option<(u32, usize)>,
}

impl Plan {
    fn new(peers : usize, players : usize, delay : u32, steps : u32) -> Self {
        Self {
            peers,
            players,
            founders : peers,
            delay,
            steps,
            time_sync : true,
            joins : vec![0; peers],
            stops : vec![u32::MAX; peers],
            rejoins : vec![u32::MAX; peers],
            return_incarnations : vec![1; peers],
            start_frame : 0,
            prompt_remove : None,
        }
    }

    fn active_at(&self, peer : usize, step : u32) -> bool {
        if step < self.joins[peer] {
            return false;
        }
        if step >= self.rejoins[peer] {
            return true;
        }
        step < self.stops[peer]
    }
}

struct Run {
    sessions : Vec<Session>,
    // Each peer's confirmed (frame, checksum)s.
    confirmed : Vec<Vec<(u32, u64)>>,
}

fn run(plan : &Plan) -> Run {
    let mut state = start_state(plan.players, plan.founders);
    if plan.start_frame > 0 {
        let mut sim = sim(state);
        for _ in 0..plan.start_frame {
            sim.tick(PlayerInputs::default());
        }
        state = sim.state;
    }
    let mut founders = Vec::new();
    for p in 0..plan.founders {
        founders.push(PeerId(p as u8));
    }

    let mut sessions = Vec::new();
    for p in 0..plan.peers {
        let mut config = SessionConfig::new(PeerId(p as u8), plan.peers);
        config.checksum_interval = 1;
        config.record_for_tests = true;
        config.time_sync = plan.time_sync;
        if p < plan.founders {
            sessions.push(Session::new(config, state.clone(), SEED, &founders));
        }
        else {
            sessions.push(Session::join(config, SEED));
        }
    }

    // Messages travel as bytes, as they will over a network.
    let mut in_flight : Vec<(u32, PeerId, Vec<u8>)> = Vec::new();
    let mut confirmed = vec![Vec::new(); plan.peers];
    let mut outgoing = Vec::new();
    // A machine joining mid-game asks for its players to join once it's in.
    let mut asked = vec![false; plan.peers];
    for step in 0..plan.steps {
        for p in 0..plan.peers {
            if step == plan.rejoins[p] {
                let mut config = SessionConfig::new(PeerId(p as u8), plan.peers);
                config.checksum_interval = 1;
                config.record_for_tests = true;
                config.time_sync = plan.time_sync;
                config.local_incarnation = plan.return_incarnations[p];
                sessions[p] = Session::join(config, SEED);
                asked[p] = false;
            }
        }
        if let Some((at, peer)) = plan.prompt_remove {
            if step == at {
                sessions[0].request_remove(PeerId(peer as u8));
            }
        }
        let mut i = 0;
        while i < in_flight.len() {
            if in_flight[i].0 <= step {
                let (_, to, bytes) = in_flight.remove(i);
                let p = to.0 as usize;
                if plan.active_at(p, step) {
                    let message = Message::decode(&bytes).unwrap();
                    sessions[p].receive(&message);
                }
            }
            else {
                i += 1;
            }
        }

        for p in 0..plan.peers {
            if !plan.active_at(p, step) {
                continue;
            }
            let mut input = scripted_input(p, plan.players, step);
            if p >= plan.founders && !asked[p] && sessions[p].is_joined() {
                for slot in 0..plan.players {
                    input.join(slot, false);
                }
                asked[p] = true;
            }
            sessions[p].update(input);
            sessions[p].drain_outgoing(&mut outgoing);
            for (to, message) in outgoing.drain(..) {
                let mut bytes = Vec::new();
                message.encode(&mut bytes);
                in_flight.push((step + plan.delay, to, bytes));
            }
            sessions[p].drain_confirmed_for_tests(&mut confirmed[p]);
        }
    }

    Run { sessions, confirmed }
}

// Every peer's checksum for each frame two peers both confirmed is the same, and nobody saw a desync.
fn assert_agree(run : &Run) {
    for a in 0..run.confirmed.len() {
        for b in (a + 1)..run.confirmed.len() {
            let mut j = 0;
            for &(frame, sum) in run.confirmed[a].iter() {
                while j < run.confirmed[b].len() && run.confirmed[b][j].0 < frame {
                    j += 1;
                }
                if j < run.confirmed[b].len() && run.confirmed[b][j].0 == frame {
                    assert_eq!(sum, run.confirmed[b][j].1, "peers {} and {} differ at frame {}", a, b, frame);
                }
            }
        }
    }
    for session in run.sessions.iter() {
        assert_eq!(session.stats.desyncs, 0, "{:?}", session.stats.first_desync);
    }
}

#[test]
fn single_peer_matches_plain_simulation() {
    let state = start_state(2, 1);
    let config = SessionConfig::new(PeerId(0), 1);
    let mut session = Session::new(config, state.clone(), SEED, &[PeerId(0)]);
    let mut sim = sim(state);

    for step in 0..1500 {
        let input = scripted_input(0, 2, step);
        let result = session.update(input);
        assert!(result.advanced);
        assert_eq!(result.rolled_back, 0);
        sim.tick(player_inputs(&[input]));
        assert_eq!(checksum(session.state()), checksum(&sim.state));
    }
    assert_eq!(session.confirmed_frame(), session.frame());
}

#[test]
fn state_encoding_round_trips() {
    let mut sim = sim(start_state(2, 2));
    for step in 0..1200 {
        let inputs = [scripted_input(0, 2, step), scripted_input(1, 2, step)];
        sim.tick(player_inputs(&inputs));
        let bytes = encode_state(&sim.state);
        let decoded = decode_state(&bytes).unwrap();
        assert_eq!(encode_state(&decoded), bytes);
    }
}

fn test_inputs(inputs : Vec<PeerInput>) -> Inputs {
    Inputs {
        from : PeerId(1),
        incarnation : 0,
        sent_at : 1000,
        echo : 997,
        echo_age : 1,
        frame : 990,
        ahead_16ths : -8,
        ack_frame : 992,
        received : [988, 990, 0, 995],
        stable_frame : 980,
        first_frame : 986,
        inputs,
        checksum_frame : 976,
        checksum : 0xdead_beef_0123_4567,
    }
}

fn round_trip(message : &Message) {
    let mut bytes = Vec::new();
    message.encode(&mut bytes);
    assert_eq!(Message::decode(&bytes).as_ref(), Some(message));
}

#[test]
fn messages_round_trip() {
    let mut inputs = Vec::new();
    for i in 0..40 {
        inputs.push(scripted_input(1, 4, i * 7));
    }
    let mut all_pressed = PeerInput::default();
    all_pressed.inputs = [Input::Down; MAX_LOCAL_PLAYERS];
    inputs.push(all_pressed);
    let mut add = PeerInput::default();
    add.event = Some(RosterEvent::AddPeer { peer : PeerId(3), incarnation : 1, from_frame : 1234 });
    inputs.push(add);
    let mut remove = all_pressed;
    remove.event = Some(RosterEvent::RemovePeer { peer : PeerId(2), incarnation : 1, last_frame : 1000, leave_frame : 1300 });
    inputs.push(remove);
    let mut joining = scripted_input(1, 4, 3);
    joining.join(0, false);
    joining.join(5, true);
    joining.inputs[0] = Input::None;
    joining.inputs[5] = Input::None;
    inputs.push(joining);

    round_trip(&Message::Inputs(test_inputs(inputs.clone())));
    let mut no_checksum = test_inputs(inputs.clone());
    no_checksum.checksum_frame = 0;
    no_checksum.checksum = 0;
    round_trip(&Message::Inputs(no_checksum));

    round_trip(&Message::Hello { from : PeerId(2), incarnation : 1 });

    let mut lives : [Vec<PeerLife>; MAX_PEERS] = Default::default();
    lives[0].push(PeerLife::founder(0));
    lives[1].push(PeerLife { incarnation : 0, from : 1, until : 500, leave_frame : 540 });
    lives[1].push(PeerLife { incarnation : 1, from : 700, until : NEVER, leave_frame : NEVER });
    lives[2].push(PeerLife { incarnation : 0, from : 700, until : NEVER, leave_frame : NEVER });
    round_trip(&Message::Welcome(Welcome {
        from : PeerId(0),
        from_incarnation : 0,
        to : PeerId(2),
        to_incarnation : 0,
        frame : 660,
        lives,
        state : encode_state(&start_state(1, 2)),
        inputs : vec![inputs.clone(), Vec::new(), inputs],
    }));
}

#[test]
fn bad_bytes_dont_decode() {
    let mut bytes = Vec::new();
    Message::Inputs(test_inputs(vec![PeerInput::default(); 4])).encode(&mut bytes);
    // Every truncation, extra bytes, another version, an input that isn't one.
    for len in 0..bytes.len() {
        assert_eq!(Message::decode(&bytes[..len]), None);
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert_eq!(Message::decode(&longer), None);
    let mut other_version = bytes.clone();
    other_version[0] += 1;
    assert_eq!(Message::decode(&other_version), None);
    assert_eq!(Message::decode(&[2, 0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]), None);
    // A Hello from a peer that can't be.
    assert_eq!(Message::decode(&[2, 1, 9]), None);
}

// A message a few frames behind with no presses: what a quiet game sends 60 times a second.
#[test]
fn messages_are_small() {
    let mut bytes = Vec::new();
    Message::Inputs(test_inputs(vec![PeerInput::default(); 4])).encode(&mut bytes);
    assert!(bytes.len() <= 36, "{} bytes", bytes.len());

    let mut pressed = PeerInput::default();
    pressed.inputs[0] = Input::Up;
    pressed.inputs[1] = Input::Left;
    bytes.clear();
    Message::Inputs(test_inputs(vec![pressed; 4])).encode(&mut bytes);
    assert!(bytes.len() <= 40, "{} bytes", bytes.len());
}

#[test]
fn two_peers_no_delay_agree() {
    let run = run(&Plan::new(2, 1, 1, 1200));
    assert_agree(&run);
    assert!(run.sessions[0].confirmed_frame() > 1100);
}

#[test]
fn two_peers_with_delay_roll_back_and_agree() {
    let run = run(&Plan::new(2, 2, 4, 1800));
    assert_agree(&run);
    assert!(run.sessions[0].stats.rollbacks > 0);
    assert!(run.sessions[0].confirmed_frame() > 1600);
}

#[test]
fn delay_past_the_prediction_limit_stalls_and_agrees() {
    let mut plan = Plan::new(2, 1, 12, 1200);
    plan.time_sync = false;
    let run = run(&plan);
    assert_agree(&run);
    assert!(run.sessions[0].stats.stalled > 0);
    for session in run.sessions.iter() {
        assert!(session.stats.max_rollback <= session.config.max_prediction);
    }
}

#[test]
fn four_peers_agree() {
    let run = run(&Plan::new(4, 1, 3, 1500));
    assert_agree(&run);
}

fn players_in(session : &Session) -> Vec<PlayerId> {
    session.state().player_states.valid_ids()
}

// Peer 2 joins two founders mid-game: it's welcomed, catches up, its player joins the game, and every peer agrees.
#[test]
fn a_machine_joins_mid_game() {
    let mut plan = Plan::new(3, 1, 3, 1500);
    plan.founders = 2;
    plan.joins[2] = 400;
    let run = run(&plan);
    assert_agree(&run);

    let joiner = &run.sessions[2];
    assert!(joiner.is_joined());
    assert!(joiner.stats.caught_up > 0);
    assert!(joiner.confirmed_frame() > 1300, "joiner confirmed {}", joiner.confirmed_frame());
    for session in run.sessions.iter() {
        assert!(session.lives()[2].is_present());
        assert_eq!(players_in(session), vec![player_id(PeerId(0), 0), player_id(PeerId(1), 0), player_id(PeerId(2), 0)]);
    }
    // The joiner checked frames against the others'.
    assert!(run.confirmed[2].len() > 500);
}

// Peer 2 stops dead: the coordinator removes it after the timeout, its player leaves, and the rest carry on.
#[test]
fn a_silent_machine_is_removed() {
    let mut plan = Plan::new(3, 1, 3, 1500);
    plan.stops[2] = 500;
    let run = run(&plan);
    assert_agree(&run);

    for p in 0..2 {
        let session = &run.sessions[p];
        assert!(session.lives()[2].is_removed());
        assert_eq!(players_in(session), vec![player_id(PeerId(0), 0), player_id(PeerId(1), 0)]);
        // Stalled for the disconnect timeout, then on.
        let timeout = session.config.disconnect_timeout;
        assert!(session.confirmed_frame() > 1400 - timeout, "peer {} confirmed {}", p, session.confirmed_frame());
    }
}

// The coordinator stops: the others give up on the session rather than wait for ever.
#[test]
fn losing_the_coordinator_ends_the_session() {
    let mut plan = Plan::new(2, 1, 3, 900);
    plan.stops[0] = 300;
    let run = run(&plan);
    assert!(run.sessions[1].is_removed());
}

// Messages that decode but make no sense (frames near the top of the range, a welcome for frame 0) are taken or
// dropped without overflowing: a stale or broken packet mustn't crash a peer.
#[test]
fn messages_with_frames_out_of_range_dont_panic() {
    let mut founders = Vec::new();
    founders.push(PeerId(0));
    founders.push(PeerId(1));
    let mut session = Session::new(SessionConfig::new(PeerId(0), 2), start_state(1, 2), SEED, &founders);
    session.update(PeerInput::default());

    let mut message = test_inputs(vec![PeerInput::default(); 4]);
    message.first_frame = u32::MAX - 1;
    message.ack_frame = u32::MAX;
    message.frame = u32::MAX;
    message.received = [u32::MAX; MAX_PEERS];
    message.stable_frame = u32::MAX;
    message.checksum_frame = u32::MAX;
    session.receive(&Message::Inputs(message));
    session.update(PeerInput::default());
    let mut out = Vec::new();
    session.drain_outgoing(&mut out);

    let mut joiner = Session::join(SessionConfig::new(PeerId(1), 2), SEED);
    let mut lives : [Vec<PeerLife>; MAX_PEERS] = Default::default();
    lives[0].push(PeerLife::founder(0));
    lives[1].push(PeerLife { incarnation : 0, from : 0, until : NEVER, leave_frame : NEVER });
    joiner.receive(&Message::Welcome(Welcome {
        from : PeerId(0),
        from_incarnation : 0,
        to : PeerId(1),
        to_incarnation : 0,
        frame : 0,
        lives,
        state : encode_state(&start_state(1, 1)),
        inputs : vec![Vec::new(), Vec::new()],
    }));
    assert!(!joiner.is_joined());
}

// A session can start from a state advanced to a nonzero frame, and a machine joining later still catches up.
#[test]
fn a_nonzero_start_frame_late_joiner_agrees() {
    let mut plan = Plan::new(3, 1, 3, 900);
    plan.founders = 2;
    plan.start_frame = 60;
    plan.joins[2] = 100;
    let run = run(&plan);
    assert_agree(&run);
    let joiner = &run.sessions[2];
    assert!(joiner.is_joined());
    assert!(joiner.stats.caught_up > 0);
    assert!(joiner.confirmed_frame() > 700);
    for session in run.sessions.iter() {
        assert!(session.lives()[2].is_present());
        assert_eq!(players_in(session), vec![player_id(PeerId(0), 0), player_id(PeerId(1), 0), player_id(PeerId(2), 0)]);
    }
}

// A peer removed after a timeout can rejoin the same slot with a new incarnation and carry on agreeing.
#[test]
fn a_removed_machine_rejoins_the_same_slot_with_a_new_incarnation() {
    let mut plan = Plan::new(3, 1, 3, 2200);
    plan.founders = 2;
    plan.joins[2] = 100;
    plan.stops[2] = 300;
    plan.rejoins[2] = 1300;
    plan.return_incarnations[2] = 1;
    let run = run(&plan);
    assert_agree(&run);
    for p in 0..2 {
        let session = &run.sessions[p];
        assert!(session.lives()[2].is_present());
        assert!(!session.lives()[2].is_removed());
        assert_eq!(session.lives()[2].incarnation, 1);
        assert_eq!(players_in(session), vec![player_id(PeerId(0), 0), player_id(PeerId(1), 0), player_id(PeerId(2), 0)]);
    }
    let rejoiner = &run.sessions[2];
    assert!(rejoiner.is_joined());
    assert!(rejoiner.stats.caught_up > 0);
    assert!(rejoiner.confirmed_frame() > 1800, "confirmed {}", rejoiner.confirmed_frame());
}

// The coordinator can remove a peer immediately (a leave notice), without waiting for the disconnect timeout.
#[test]
fn the_coordinator_can_remove_a_peer_promptly() {
    let mut plan = Plan::new(3, 1, 3, 800);
    plan.stops[2] = 50;
    plan.prompt_remove = Some((50, 2));
    let run = run(&plan);
    assert_agree(&run);
    for p in 0..2 {
        let session = &run.sessions[p];
        assert!(session.lives()[2].is_removed());
        // The disconnect timeout is 300 updates; prompt removal shouldn't stall that long.
        assert!(session.confirmed_frame() > 650, "peer {} confirmed {}", p, session.confirmed_frame());
    }
}
