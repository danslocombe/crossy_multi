// Reactions: what the client does because the game changed (sounds, dust, corpses, the round's winner), fed
// consecutive simulation frames by one driver so they're right under rollback. See docs/reactions.md.
//
// Each tick, after the simulation, `react` runs:
//   - the committed pass: every reaction (COMMITTED_REACTIONS) on each newly committed frame pair, exactly once, in
//     order. In a local game that's one pair a tick (committed is the present).
//   - the speculative pass (networked games): SPECULATIVE_REACTIONS on the predicted frames past committed, each event
//     fired once by key (FiredKeys), even when a rollback replays its frame or it later becomes committed.
//
// A reaction diffs its pair (prev, next) and reads positions and randomness from them, not from entity counters,
// so every peer reacts the same way.

use crossy_multi_core::crossy_ruleset::{AliveState, CrossyRulesetFST};
use crossy_multi_core::map::Map;
use crossy_multi_core::player::MoveState;
use crossy_multi_core::{GameState, PlayerId};
use crossy_rollback::{FiredKeys, ReactionCursor, ReactionKey};
use froggy_rand::FroggyRand;

use crate::audio;
use crate::client::Client;
use crate::entities::{create_dust, EntityContainer};
use crate::player_local::PlayerLocal;
use crossy_multi_core::math::V2;

// ReactionKey kinds.
const HOP_START: u8 = 1;

pub struct Reactions {
    cursor: ReactionCursor,
    fired: FiredKeys,
}

impl Reactions {
    pub fn new() -> Self {
        Self {
            cursor: ReactionCursor::new(0),
            fired: FiredKeys::new(),
        }
    }
}

// The frames to react to, and what to read them from: the session's history in a networked game, the client's
// timeline in a local one (which keeps the frame before the present).
struct Frames<'a> {
    committed: u32,
    top: u32,
    session: Option<&'a crossy_rollback::Session>,
    timeline: &'a crossy_rollback::Timeline,
}

impl<'a> Frames<'a> {
    fn state_at(&self, frame: u32) -> Option<&'a GameState> {
        match self.session {
            Some(session) => session.state_at(frame),
            None => self.timeline.state_at(frame),
        }
    }

    fn map(&self) -> &'a Map {
        match self.session {
            Some(session) => session.map(),
            None => self.timeline.map(),
        }
    }
}

// Every reaction, in the order the committed pass runs them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reaction {
    Hops,
    Deaths,
    RoundEnd,
    RoundStart,
}

const COMMITTED_REACTIONS: [Reaction; 4] = [Reaction::Hops, Reaction::Deaths, Reaction::RoundEnd, Reaction::RoundStart];

// Reactions that also run on predicted frames, each firing once by key: this window's own hops, which only change
// if someone we haven't heard from pushes us first, and should feel instant.
const SPECULATIVE_REACTIONS: [Reaction; 1] = [Reaction::Hops];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Committed,
    Speculative,
}

// Consecutive simulation frames, and what reactions read alongside them.
struct FramePair<'a> {
    prev: &'a GameState,
    next: &'a GameState,
    map: &'a Map,
    // This window's player in a networked game.
    local_player: Option<PlayerId>,
}

pub fn react(client: &mut Client) {
    let reactions = &mut client.reactions;

    let (frames, local_player) = match client.net.as_ref() {
        Some(net) => (Frames {
            committed: net.session.committed_frame(),
            top: net.session.frame(),
            session: Some(&net.session),
            timeline: &client.timeline,
        }, Some(net.local_player)),
        None => (Frames {
            committed: client.timeline.top_frame(),
            top: client.timeline.top_frame(),
            session: None,
            timeline: &client.timeline,
        }, None),
    };

    // A new game (a new timeline) starts again from frame 0.
    if frames.committed < reactions.cursor.reacted_to() {
        reactions.cursor = ReactionCursor::new(frames.committed.saturating_sub(1));
        reactions.fired = FiredKeys::new();
    }

    let mut effects = Effects {
        players: &mut client.entities.players,
        dust: &mut client.entities.dust,
        bubbles: &mut client.entities.bubbles,
        corpses: &mut client.entities.corpses,
        visual_effects: &mut client.visual_effects,
        big_text: &mut client.big_text_controller,
    };

    for f in reactions.cursor.committed_frames(frames.committed) {
        // Frames run without the client ticking (start_round's fast forward) aren't kept: nothing to react to.
        let (Some(prev), Some(next)) = (frames.state_at(f - 1), frames.state_at(f)) else {
            continue;
        };
        let pair = FramePair { prev, next, map: frames.map(), local_player };
        for reaction in COMMITTED_REACTIONS {
            run_reaction(reaction, &pair, Pass::Committed, &mut reactions.fired, &mut effects);
        }
    }

    if local_player.is_some() {
        for f in (frames.committed + 1)..=frames.top {
            let (Some(prev), Some(next)) = (frames.state_at(f - 1), frames.state_at(f)) else {
                continue;
            };
            let pair = FramePair { prev, next, map: frames.map(), local_player };
            for reaction in SPECULATIVE_REACTIONS {
                run_reaction(reaction, &pair, Pass::Speculative, &mut reactions.fired, &mut effects);
            }
        }
    }
    reactions.fired.forget_through(frames.committed);
}

fn run_reaction(reaction: Reaction, pair: &FramePair, pass: Pass, fired: &mut FiredKeys, effects: &mut Effects) {
    match reaction {
        Reaction::Hops => react_to_hops(pair, pass, fired, effects),
        Reaction::Deaths => react_to_deaths(pair, effects),
        Reaction::RoundEnd => react_to_round_end(pair, effects),
        Reaction::RoundStart => react_to_round_start(pair, effects),
    }
}

// What reactions change.
struct Effects<'a> {
    players: &'a mut EntityContainer<PlayerLocal>,
    dust: &'a mut EntityContainer<crate::entities::Dust>,
    bubbles: &'a mut EntityContainer<crate::entities::Bubble>,
    corpses: &'a mut EntityContainer<crate::entities::Corpse>,
    visual_effects: &'a mut crate::client::VisualEffects,
    big_text: &'a mut crate::bigtext::BigTextController,
}

fn player_entity<'a>(players: &'a mut EntityContainer<PlayerLocal>, id: PlayerId) -> Option<&'a mut PlayerLocal> {
    for player in players.inner.iter_mut() {
        if player.player_id == id {
            return Some(player);
        }
    }
    None
}

// A player standing still in prev is hopping (or being pushed) in next: the hop sound, the push sound and rumble,
// and dust where they hopped from. Speculative for this window's own player (fired once by key), committed for
// everyone else.
fn react_to_hops(pair: &FramePair, pass: Pass, fired: &mut FiredKeys, effects: &mut Effects) {
    let (prev, next) = (pair.prev, pair.next);
    for (id, player) in next.player_states.iter() {
        let speculative = Some(id) == pair.local_player;
        if pass == Pass::Speculative && !speculative {
            continue;
        }
        let MoveState::Moving(moving) = player.move_state else {
            continue;
        };
        let Some(before) = prev.player_states.get(id) else {
            continue;
        };
        if !matches!(before.move_state, MoveState::Stationary) {
            continue;
        }
        if speculative && !fired.fire_once(ReactionKey { kind: HOP_START, subject: id.0, frame: next.frame_id }) {
            continue;
        }

        let Some(entity) = player_entity(effects.players, id) else {
            continue;
        };

        // @Hack
        let sound = match id.0 {
            1 => "move1",
            2 => "move2",
            3 => "move3",
            4 => "move4",
            _ => "move_alt",
        };
        audio::play(sound);

        if moving.push_info.pushing.is_some() {
            audio::play("push");
            effects.visual_effects.set_gamepad_vibration(entity.controller_id, entity.steam_controller_id);
        }
        if moving.push_info.pushed_by.is_some() {
            effects.visual_effects.set_gamepad_vibration(entity.controller_id, entity.steam_controller_id);
        }

        let from = pair.map.realise_pos(prev.frame_id, &before.pos, &prev.rules_state.fst);
        let from = V2::new(from.x as f32, from.y as f32);
        let rand = FroggyRand::from_hash((id.0, next.frame_id));
        let particles = crate::entities::particles_config();
        for i in 0..particles.hop_dust_count {
            let rand = rand.subrand(i);

            let mut alt_skin_color = crate::WHITE;
            if let Some(player) = effects.players.inner.iter().find(|x| x.player_id == player.id) {
                alt_skin_color = player.skin.color;
            }

            create_dust(rand, effects.dust, particles.hop_dust_offset, from * 8.0 + V2::new(4.0, 4.0), alt_skin_color);
        }
    }
}

// Alive in prev, dead in next: the corpse (or drowning bubbles), the sound, shake, whiteout and rumble; the player
// stops being drawn.
fn react_to_deaths(pair: &FramePair, effects: &mut Effects) {
    let (prev, next, map) = (pair.prev, pair.next, pair.map);
    for (id, player) in next.player_states.iter() {
        if prev.rules_state.fst.get_player_alive(id) != AliveState::Alive || next.rules_state.fst.get_player_alive(id) != AliveState::Dead {
            continue;
        }
        let Some(entity) = player_entity(effects.players, id) else {
            continue;
        };
        let public = player.to_public(next.get_round_id(), next.frame_id, map, &next.rules_state.fst);
        entity.created_corpse = true;
        entity.kill_animation(effects.visual_effects, Some(&public), next, map, next.frame_id, effects.corpses, effects.bubbles);
    }
}

// The round's last moments start (Round to RoundCooldown): the winner's face and text, or no winner.
fn react_to_round_end(pair: &FramePair, effects: &mut Effects) {
    let (CrossyRulesetFST::Round(_), CrossyRulesetFST::RoundCooldown(cooldown)) = (&pair.prev.rules_state.fst, &pair.next.rules_state.fst) else {
        return;
    };
    let mut winner = None;
    for (player_id, alive_state) in cooldown.round_state.alive_states.iter() {
        if let AliveState::Alive = alive_state {
            winner = Some(player_id);
            break;
        }
    }
    effects.big_text.announce_round_end(winner, effects.players);
}

// A round's countdown starts, or the game goes back to the lobby: last round's dead are drawn again.
fn react_to_round_start(pair: &FramePair, effects: &mut Effects) {
    let into_warmup = matches!(pair.next.rules_state.fst, CrossyRulesetFST::RoundWarmup(_))
        && !matches!(pair.prev.rules_state.fst, CrossyRulesetFST::RoundWarmup(_));
    let into_lobby = matches!(pair.next.rules_state.fst, CrossyRulesetFST::Lobby { .. })
        && !matches!(pair.prev.rules_state.fst, CrossyRulesetFST::Lobby { .. });
    if !into_warmup && !into_lobby {
        return;
    }
    for player in effects.players.inner.iter_mut() {
        player.created_corpse = false;
    }
}
