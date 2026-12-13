use super::*;

fn key(kind : u8, subject : u8, frame : u32) -> ReactionKey {
    ReactionKey { kind, subject, frame }
}

#[test]
fn the_cursor_gives_each_frame_once_in_order() {
    let mut cursor = ReactionCursor::new(10);
    let mut seen = Vec::new();
    // committed moves on irregularly, sometimes not at all, sometimes several frames at once (catching up).
    for committed in [10, 11, 11, 14, 15, 15, 15, 30, 31] {
        for f in cursor.committed_frames(committed) {
            seen.push(f);
        }
    }
    let expected : Vec<u32> = (11..=31).collect();
    assert_eq!(seen, expected);
    assert_eq!(cursor.reacted_to(), 31);
    // Never goes back.
    assert!(cursor.committed_frames(20).is_empty());
}

#[test]
fn a_key_fires_once_even_replayed_or_moved_a_little() {
    let mut fired = FiredKeys::new();
    assert!(fired.fire_once(key(1, 0, 100)));
    // The same frame replayed after a rollback.
    assert!(!fired.fire_once(key(1, 0, 100)));
    // Moved a frame or two by a rollback: the same event.
    assert!(!fired.fire_once(key(1, 0, 102)));
    assert!(!fired.fire_once(key(1, 0, 98)));
    // Further away, another subject, or another kind: different events.
    assert!(fired.fire_once(key(1, 0, 110)));
    assert!(fired.fire_once(key(1, 1, 100)));
    assert!(fired.fire_once(key(2, 0, 100)));
}

#[test]
fn keys_are_forgotten_once_well_behind_committed() {
    let mut fired = FiredKeys::new();
    fired.fire_once(key(1, 0, 100));
    fired.fire_once(key(1, 0, 120));
    fired.forget_through(101);
    // Still within SAME_EVENT_FRAMES: a committed pass at 102 must still match it.
    assert!(fired.has_fired(key(1, 0, 102)));
    fired.forget_through(100 + SAME_EVENT_FRAMES + 1);
    assert!(!fired.has_fired(key(1, 0, 100)));
    assert!(fired.has_fired(key(1, 0, 120)));
    assert_eq!(fired.len(), 1);
}
