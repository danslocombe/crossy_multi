use super::*;
use crossy_multi_core::crossy_ruleset::GameConfig;
use crossy_multi_core::Join;

const SEED : u32 = 77;

// The coordinator and a machine joining it, messages arriving the next update.
fn coordinator_and_joiner() -> (NetPeer, NetPeer) {
    let mut config = GameConfig::default();
    config.bypass_lobby = true;
    let coordinator = NetPeer::new(SessionConfig::new(PeerId(0), 2), GameState::new(config), SEED, &[PeerId(0)]);
    let joiner = NetPeer::join(SessionConfig::new(PeerId(1), 2), SEED);
    (coordinator, joiner)
}

fn exchange(a : &mut NetPeer, b : &mut NetPeer, out : &mut Vec<(PeerId, Vec<u8>)>) {
    a.drain_outgoing(out);
    for (_, bytes) in out.drain(..) {
        b.receive(a.local_peer(), &bytes);
    }
    b.drain_outgoing(out);
    for (_, bytes) in out.drain(..) {
        a.receive(b.local_peer(), &bytes);
    }
}

// Someone presses (asks to join) while their machine is still waiting for its welcome: the join waits for it, the
// player isn't reported gone meanwhile (their device stays theirs), and they're in once it's committed.
#[test]
fn a_join_asked_before_the_welcome_goes_in_after_it() {
    let (mut coordinator, mut joiner) = coordinator_and_joiner();
    let player = player_id(PeerId(1), 0);
    let mut gone = Vec::new();
    let mut out = Vec::new();
    let mut asked = PlayerInputs::default();
    asked.joins.push(Join { player, bot : false });

    let mut in_game_at = None;
    for update in 0..600 {
        coordinator.update(&PlayerInputs::default(), &mut gone);
        let inputs = if update == 0 { asked.clone() } else { PlayerInputs::default() };
        joiner.update(&inputs, &mut gone);
        if in_game_at.is_none() {
            assert!(!gone.contains(&player), "reported gone at update {} (joined {})", update, joiner.session.is_joined());
        }
        if in_game_at.is_none() && joiner.committed().player_states.contains(player) {
            in_game_at = Some(update);
        }
        exchange(&mut coordinator, &mut joiner, &mut out);
    }
    assert!(joiner.session.is_joined());
    assert!(in_game_at.is_some(), "never joined the game");
    assert!(coordinator.committed().player_states.contains(player));
    assert!(!joiner.is_joining(0));
}
