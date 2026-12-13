// The bookkeeping for client reactions under rollback (docs/reactions.md): which frames a client's reactions see
// each tick, and which speculative reactions have already fired. No effects here: the client's reactions diff the
// frame pairs it's given.
//
// Every tick, after the session's update:
//   for f in cursor.committed_frames(session.committed_frame()) { react(committed, state_at(f - 1), state_at(f)) }
//   for f in committed + 1 ..= frame { react(speculative, state_at(f - 1), state_at(f)) }
//   fired.forget_through(committed)
// with speculative reactions (and committed ones that may already have fired speculatively) going through
// fired.fire_once.

use std::ops::RangeInclusive;

// The last frame the committed reactions have seen.
#[derive(Debug, Clone, Copy)]
pub struct ReactionCursor {
    reacted_to : u32,
}

impl ReactionCursor {
    // Reactions start after `frame` (the state a session or game starts from: nothing happened to get there).
    pub fn new(frame : u32) -> Self {
        Self { reacted_to : frame }
    }

    pub fn reacted_to(&self) -> u32 {
        self.reacted_to
    }

    // The frames newly committed since the last call, in order: each frame f is given exactly once (its reactions
    // see frames f - 1 and f). Empty if committed hasn't moved on.
    pub fn committed_frames(&mut self, committed : u32) -> RangeInclusive<u32> {
        if committed <= self.reacted_to {
            // An empty range.
            return 1..=0;
        }
        let frames = (self.reacted_to + 1)..=committed;
        self.reacted_to = committed;
        frames
    }
}

// What a reaction reacted to: its kind (the client's own numbering), who to (a player id, or 0), and the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReactionKey {
    pub kind : u8,
    pub subject : u8,
    pub frame : u32,
}

// Speculative reactions fired for frames that aren't committed yet (and the committed frame's, until the committed pass
// has seen it).
#[derive(Debug, Clone, Default)]
pub struct FiredKeys {
    keys : Vec<ReactionKey>,
}

// A rollback can move an event a frame or two (a hop that starts a frame later once a push is known); it's the
// same event, not a new one.
pub const SAME_EVENT_FRAMES : u32 = 2;

impl FiredKeys {
    pub fn new() -> Self {
        Self { keys : Vec::new() }
    }

    // Whether to fire: false if the same kind and subject already fired within SAME_EVENT_FRAMES of this frame.
    // Records it when it fires.
    pub fn fire_once(&mut self, key : ReactionKey) -> bool {
        for fired in self.keys.iter() {
            if fired.kind == key.kind && fired.subject == key.subject && fired.frame.abs_diff(key.frame) <= SAME_EVENT_FRAMES {
                return false;
            }
        }
        self.keys.push(key);
        true
    }

    // Whether this already fired (within SAME_EVENT_FRAMES), without recording anything.
    pub fn has_fired(&self, key : ReactionKey) -> bool {
        for fired in self.keys.iter() {
            if fired.kind == key.kind && fired.subject == key.subject && fired.frame.abs_diff(key.frame) <= SAME_EVENT_FRAMES {
                return true;
            }
        }
        false
    }

    // Forgets keys for frames the committed pass has now seen, keeping SAME_EVENT_FRAMES more (a speculative event a
    // rollback moved later than its key must still match).
    pub fn forget_through(&mut self, committed : u32) {
        let keep_from = committed.saturating_sub(SAME_EVENT_FRAMES);
        let mut i = 0;
        while i < self.keys.len() {
            if self.keys[i].frame < keep_from {
                self.keys.swap_remove(i);
            }
            else {
                i += 1;
            }
        }
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }
}

#[cfg(test)]
mod tests;
