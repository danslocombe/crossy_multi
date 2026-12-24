use crossy_multi_core::PlayerInputs;

use super::*;
use crate::net_game::NetArgs;

#[test]
fn a_local_game_is_its_timeline() {
    let mut game = Game::new_local(GameConfig::default(), "game_tests");
    assert!(!game.is_online());
    assert!(game.net().is_none());
    assert!(game.net_mut().is_none());
    assert_eq!(game.local_peer(), None);
    assert_eq!(game.map().get_seed(), Map::new("game_tests").get_seed());

    let start = game.frame();
    game.local_mut().unwrap().tick(PlayerInputs::default());

    // One present for everything: nothing's predicted, and the tick's reactions have both of its frames.
    assert_eq!(game.frame(), start + 1);
    assert_eq!(game.committed_frame(), start + 1);
    assert_eq!(game.view().frame_id, start + 1);
    assert_eq!(game.committed().frame_id, start + 1);
    assert_eq!(game.predicted().frame_id, start + 1);
    assert!(game.state_at(start).is_some());
    assert!(game.state_at(start + 1).is_some());
    assert!(game.events_at(start + 1).is_some());
}

#[test]
fn an_online_game_has_no_local_one() {
    // Any free port, and nobody at the other end: only this window's session is looked at.
    let args = NetArgs {
        local_peer: 0,
        peers: vec!["127.0.0.1:0".parse().unwrap(), "127.0.0.1:9".parse().unwrap()],
        delay_ms: 0,
        jitter_ms: 0,
        loss: 0.0,
        bot: false,
        round: false,
        device: None,
        loopback: false,
    };
    let mut game = match NetGame::start(&args, 1234) {
        Ok(net) => Game::Online(net),
        Err(e) => panic!("{}", e),
    };
    assert!(game.is_online());
    assert!(game.local_mut().is_none());
    assert_eq!(game.local_peer(), Some(PeerId(0)));
    assert_eq!(game.map().get_seed(), 1234);

    for _ in 0..10 {
        game.net_mut().unwrap().tick(&PlayerInputs::default());
        let session = &game.net().unwrap().peer.session;
        assert_eq!(game.frame(), session.frame());
        assert_eq!(game.committed_frame(), session.committed_frame());
        assert_eq!(game.predicted().frame_id, game.frame());
        assert_eq!(game.committed().frame_id, game.committed_frame());
        assert!(game.committed_frame() <= game.frame());
    }
    assert!(game.frame() > 0);
}
