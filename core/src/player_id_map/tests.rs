use super::*;

#[test]
fn players_keep_their_bucket_and_newcomers_take_the_first_free_one() {
    let mut map = PlayerIdMap::new();
    map.set(PlayerId(17), 'a');
    map.set(PlayerId(3), 'b');
    map.set(PlayerId(9), 'c');
    assert_eq!(map.valid_ids(), vec![PlayerId(17), PlayerId(3), PlayerId(9)]);
    assert_eq!(map.bucket_of(PlayerId(9)), Some(2));

    // Leaving frees a bucket; the next player takes it, and nobody else moves.
    map.remove(PlayerId(3));
    map.set(PlayerId(24), 'd');
    assert_eq!(map.valid_ids(), vec![PlayerId(17), PlayerId(24), PlayerId(9)]);
    assert_eq!(map.bucket_of(PlayerId(9)), Some(2));

    // Setting a player already there keeps their bucket.
    map.set(PlayerId(17), 'e');
    assert_eq!(map.get(PlayerId(17)), Some(&'e'));
    assert_eq!(map.bucket_of(PlayerId(17)), Some(0));
    assert_eq!(map.get(PlayerId(3)), None);
}

#[test]
fn holds_max_players() {
    let mut map = PlayerIdMap::new();
    for i in 0..MAX_PLAYERS {
        assert!(!map.is_full());
        map.set(PlayerId(i as u8 * 4), i);
    }
    assert!(map.is_full());
    assert_eq!(map.count_populated(), MAX_PLAYERS);
}
