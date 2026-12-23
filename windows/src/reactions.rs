// Reactions: what the client does because something happened in the game (sounds, dust, corpses, the round's
// winner). Core's simulation emits events (crossy_multi_core::events) as it ticks; one driver feeds them here, frame
// by frame, so they're right under rollback. See docs/reactions.md.
//
// Each tick, after the simulation, `react` runs:
//   - the committed pass: each newly committed frame's events, exactly once, in order: those whose policy is
//     Committed, and Speculative ones that haven't fired yet. In a local game that's one frame a tick (committed is
//     the present).
//   - the speculative pass (networked games): the events of the predicted frames past committed whose policy is
//     Speculative, each fired once by key (FiredKeys), even when a rollback replays its frame or it later becomes
//     committed.
// How patient each kind of event is, is `policy`.
//
// A reaction reads positions and randomness from its frame (the event, and the states before and after it), not
// from entity counters, so every peer reacts the same way.

use crossy_multi_core::events::{DeathCause, Event};
use crossy_multi_core::skin::PlayerSkin;
use crossy_multi_core::map::Map;
use crossy_multi_core::{GameState, PlayerId, Pos};
use crossy_rollback::{peer_of, FiredKeys, PeerId, ReactionCursor, ReactionKey};
use froggy_rand::FroggyRand;

use crate::audio;
use crate::client::Client;
use crate::entities::{create_dust, EntityContainer};
use crate::player_local::PlayerLocal;
use crossy_multi_core::math::V2;

// ReactionKey kinds, for the events that can fire speculatively.
const KEY_HOP: u8 = 1;
const KEY_PUSHED: u8 = 2;

pub struct Reactions {
    cursor: ReactionCursor,
    fired: FiredKeys,
    // Set on a join: suppress reactions until the session has caught up to this frame.
    skip_until: Option<u32>,
}

impl Reactions {
    pub fn new() -> Self {
        Self {
            cursor: ReactionCursor::new(0),
            fired: FiredKeys::new(),
            skip_until: None,
        }
    }

    // A joined client starts reacting only after the host frame it joined at (no historical catch-up burst).
    pub fn start_at(&mut self, frame: u32) {
        self.cursor = ReactionCursor::new(frame);
        self.fired = FiredKeys::new();
        self.skip_until = Some(frame);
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

    fn events_at(&self, frame: u32) -> Option<&'a [Event]> {
        match self.session {
            Some(session) => session.events_at(frame),
            None => self.timeline.events_at(frame),
        }
    }

    fn map(&self) -> &'a Map {
        match self.session {
            Some(session) => session.map(),
            None => self.timeline.map(),
        }
    }
}

// When an event's effects show.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Policy {
    // Once its frame is committed: it won't be undone.
    Committed,
    // As soon as it's predicted, once (by key). A rollback that undoes it lets it finish.
    Speculative,
}

// How patient each kind of event is. local_peer: this window's peer in a networked game (its players are its).
fn policy(event: &Event, local_peer: Option<PeerId>) -> Policy {
    match event {
        // This window's own players' hops (and being pushed) only change if someone we haven't heard from pushes
        // first, and should feel instant. Everyone else's are seen late in the view anyway.
        Event::Hop { player, .. } | Event::Pushed { player, .. } => {
            if Some(peer_of(*player)) == local_peer {
                Policy::Speculative
            }
            else {
                Policy::Committed
            }
        }
        // A push we didn't know about can save a toad, and a round that seemed over can go on. A new player is shown
        // only once their join is committed (everything about them is final then).
        Event::Slide { .. }
        | Event::Death { .. }
        | Event::Joined { .. }
        | Event::Left { .. }
        | Event::SkinChanged { .. }
        | Event::RoundCountdown { .. }
        | Event::Countdown { .. }
        | Event::RoundStarted { .. }
        | Event::RoundEnded { .. }
        | Event::RoundWon { .. }
        | Event::GameWon { .. }
        | Event::BackToLobby
        | Event::FlyCaught { .. }
        | Event::PrizeTaken { .. }
        | Event::Yanked { .. }
        | Event::Overtime
        | Event::FliesClock { .. } => Policy::Committed,
    }
}

// The key a speculative event fires once by.
fn reaction_key(event: &Event, frame: u32) -> ReactionKey {
    match event {
        Event::Hop { player, .. } => ReactionKey { kind: KEY_HOP, subject: player.0, frame },
        Event::Pushed { player, .. } => ReactionKey { kind: KEY_PUSHED, subject: player.0, frame },
        _ => ReactionKey { kind: 0, subject: 0, frame },
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Committed,
    Speculative,
}

// One frame's events, and what reactions read alongside them: the states before and after it.
struct Frame<'a> {
    prev: &'a GameState,
    next: &'a GameState,
    events: &'a [Event],
    map: &'a Map,
}

// A window not showing the game (its menu's open) doesn't react to it: when it's back, what happened meanwhile is
// past (sounds, shakes), and what lasts is drawn from the state (PlayerLocal::is_drawn).
pub fn skip(client: &mut Client) {
    let committed = match client.session.game.net.as_ref() {
        Some(net) => net.peer.session.committed_frame(),
        None => client.session.game.local.top_frame(),
    };
    client.session.reactions.cursor = ReactionCursor::new(committed);
    client.session.reactions.fired.forget_through(committed);
}

pub fn react(client: &mut Client) {
    let reactions = &mut client.session.reactions;

    let (frames, local_peer) = match client.session.game.net.as_ref() {
        Some(net) => (Frames {
            committed: net.peer.session.committed_frame(),
            top: net.peer.session.frame(),
            session: Some(&net.peer.session),
            timeline: &client.session.game.local,
        }, Some(PeerId(net.local_peer as u8))),
        None => (Frames {
            committed: client.session.game.local.top_frame(),
            top: client.session.game.local.top_frame(),
            session: None,
            timeline: &client.session.game.local,
        }, None),
    };

    if let Some(target) = reactions.skip_until {
        if frames.committed < target {
            reactions.cursor = ReactionCursor::new(frames.committed);
            reactions.fired = FiredKeys::new();
            return;
        }
        reactions.cursor = ReactionCursor::new(frames.committed);
        reactions.fired = FiredKeys::new();
        reactions.skip_until = None;
        return;
    }

    // A new game (a new timeline) starts again from frame 0.
    if frames.committed < reactions.cursor.reacted_to() {
        reactions.cursor = ReactionCursor::new(frames.committed.saturating_sub(1));
        reactions.fired = FiredKeys::new();
    }

    let mut effects = Effects {
        players: &mut client.scene.world.entities.players,
        dust: &mut client.scene.world.entities.dust,
        bubbles: &mut client.scene.world.entities.bubbles,
        corpses: &mut client.scene.world.entities.corpses,
        visual_effects: &mut client.ui.visual_effects,
        big_text: &mut client.ui.big_text_controller,
    };

    for f in reactions.cursor.committed_frames(frames.committed) {
        // Frames run without the client ticking (start_round's fast forward) aren't kept: nothing to react to.
        let Some(frame) = frame_at(&frames, f) else {
            continue;
        };
        react_to_frame(&frame, Pass::Committed, local_peer, &mut reactions.fired, &mut effects);
    }

    // Across a round changeover the view stays at committed (NetGame::view): nothing from the next round yet.
    if let (Some(_), Some(committed)) = (local_peer, frames.state_at(frames.committed)) {
        let committed_round = committed.get_round_id();
        let committed_in_lobby = committed.rules_state.fst.in_lobby();
        for f in (frames.committed + 1)..=frames.top {
            let Some(frame) = frame_at(&frames, f) else {
                continue;
            };
            if frame.next.get_round_id() != committed_round || frame.next.rules_state.fst.in_lobby() != committed_in_lobby {
                continue;
            }
            react_to_frame(&frame, Pass::Speculative, local_peer, &mut reactions.fired, &mut effects);
        }
    }
    reactions.fired.forget_through(frames.committed);
}

fn frame_at<'a>(frames: &Frames<'a>, f: u32) -> Option<Frame<'a>> {
    let prev = frames.state_at(f - 1)?;
    let next = frames.state_at(f)?;
    let events = frames.events_at(f)?;
    Some(Frame { prev, next, events, map: frames.map() })
}

fn react_to_frame(frame: &Frame, pass: Pass, local_peer: Option<PeerId>, fired: &mut FiredKeys, effects: &mut Effects) {
    for event in frame.events.iter() {
        let fire = match (policy(event, local_peer), pass) {
            (Policy::Committed, Pass::Committed) => true,
            (Policy::Committed, Pass::Speculative) => false,
            // Fires on whichever pass sees it first: predicted, or committed if it was never predicted (it arrived
            // with a late input, or this is a local game).
            (Policy::Speculative, _) => fired.fire_once(reaction_key(event, frame.next.frame_id)),
        };
        if fire {
            react_to_event(frame, event, effects);
        }
    }
}

fn react_to_event(frame: &Frame, event: &Event, effects: &mut Effects) {
    match event {
        Event::Hop { player, from, pushing, .. } => {
            react_to_hop(frame, *player, *from, effects);
            if pushing.is_some() {
                audio::play("push");
                rumble(effects, *player);
            }
        }
        Event::Pushed { player, from, .. } => {
            react_to_hop(frame, *player, *from, effects);
            rumble(effects, *player);
        }
        Event::Death { player, cause } => react_to_death(frame, *player, *cause, effects),
        Event::Joined { player } => react_to_join(frame, *player, effects),
        Event::SkinChanged { player, skin } => react_to_skin_change(*player, *skin, effects),
        Event::RoundEnded { winner, .. } => effects.big_text.announce_round_end(*winner, effects.players),
        Event::RoundCountdown { round_id } => {
            if *round_id == 1 {
                // Off from the lobby: the game starts.
                effects.big_text.intro();
                effects.visual_effects.whiteout();
                effects.visual_effects.screenshake();
                audio::play("car");
            }
            effects.visual_effects.noise();
            reset_players(effects);
        }
        Event::Countdown { seconds_left, .. } => effects.big_text.countdown(*seconds_left),
        Event::RoundStarted { .. } => effects.big_text.go(),
        Event::GameWon { .. } => effects.big_text.champion(),
        Event::BackToLobby => {
            effects.visual_effects.noise();
            effects.visual_effects.whiteout();
            effects.visual_effects.screenshake();
            reset_players(effects);
        }
        Event::FlyCaught { player, pos } => react_to_fly_caught(frame, *player, *pos, effects),
        Event::PrizeTaken { player, from, pos } => react_to_prize_taken(frame, *player, *from, *pos, effects),
        Event::Yanked { player, from, .. } => react_to_yank(frame, *player, *from, effects),
        Event::Overtime => {
            effects.visual_effects.noise();
            effects.visual_effects.screenshake();
            audio::play("countdown_go");
        }
        // The flies clock's last seconds beep.
        Event::FliesClock { seconds_left } => {
            if (*seconds_left as u32) <= crate::client::flies_hud_config().clock_beep_seconds {
                audio::play("countdown");
            }
        }
        Event::Slide { .. } | Event::Left { .. } | Event::RoundWon { .. } => {}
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

fn rumble(effects: &mut Effects, id: PlayerId) {
    if let Some(entity) = player_entity(effects.players, id) {
        effects.visual_effects.set_gamepad_vibration(entity.controller_id, entity.steam_controller_id);
    }
}

// A player sets off (hopping, or pushed): their hop sound, and dust where they set off from.
fn react_to_hop(frame: &Frame, id: PlayerId, from: Pos, effects: &mut Effects) {
    let Some(entity) = player_entity(effects.players, id) else {
        return;
    };
    // The dust takes on some of the player's colour.
    let skin_color = entity.skin.color;

    // The first four players in the game (by bucket) each have their own hop sound.
    let sound = match frame.next.player_states.bucket_of(id) {
        Some(0) => "move1",
        Some(1) => "move2",
        Some(2) => "move3",
        Some(3) => "move4",
        _ => "move_alt",
    };
    audio::play(sound);

    let from = frame.map.realise_pos(frame.prev.frame_id, &from, &frame.prev.rules_state.fst);
    let from = V2::new(from.x as f32, from.y as f32);
    let rand = FroggyRand::from_hash((id.0, frame.next.frame_id));
    let particles = crate::entities::particles_config();
    for i in 0..particles.hop_dust_count {
        let rand = rand.subrand(i);
        create_dust(rand, effects.dust, particles.hop_dust_offset, from * 8.0 + V2::new(4.0, 4.0), skin_color);
    }
}

// The corpse (or drowning bubbles), the sound, shake, whiteout and rumble, by the death's cause. (The player stops
// being drawn because they're out of the round: PlayerLocal::is_drawn.) Where they died is where they are in the
// frame, or for a toad drowned in the lobby (gone from the game in the same frame: Left), where they were going in
// the frame before. Their entity is removed after the reactions (Client::tick), so it's still here.
fn react_to_death(frame: &Frame, id: PlayerId, cause: DeathCause, effects: &mut Effects) {
    let mut state = frame.next;
    let mut player = frame.next.player_states.get(id);
    if player.is_none() {
        state = frame.prev;
        player = frame.prev.player_states.get(id);
    }
    let Some(player) = player else {
        return;
    };
    let Some(entity) = player_entity(effects.players, id) else {
        return;
    };
    entity.kill_animation(effects.visual_effects, player, cause, state, frame.map, frame.next.frame_id, effects.corpses, effects.bubbles);
}

// A player joins: the join sound, a flash, shake and rumble, and in the lobby their greeting.
fn react_to_join(frame: &Frame, id: PlayerId, effects: &mut Effects) {
    audio::play("join");
    audio::play("car");
    effects.visual_effects.whiteout();
    effects.visual_effects.screenshake();
    rumble(effects, id);
    if !frame.next.rules_state.fst.in_lobby() {
        return;
    }
    if let Some(entity) = player_entity(effects.players, id) {
        effects.big_text.trigger_dialogue(&entity.skin, entity.pos * 8.0);
    }
}

// The flies minigame: a player eats a fly: a pop of dust in their colour where it was, and a sound.
fn react_to_fly_caught(frame: &Frame, id: PlayerId, pos: crossy_multi_core::CoordPos, effects: &mut Effects) {
    let Some(entity) = player_entity(effects.players, id) else {
        return;
    };
    let color = entity.skin.color;
    rumble(effects, id);
    audio::play("menu_click");
    let rand = FroggyRand::from_hash((id.0, frame.next.frame_id, "fly"));
    let particles = crate::entities::particles_config();
    for i in 0..particles.hop_dust_count * 2 {
        create_dust(rand.subrand(i), effects.dust, particles.hop_dust_offset, tile_centre(pos), color);
    }
}

// A player takes the prize: a burst of dust in their colour where it was, a shake and a sound; stolen from someone,
// they rumble too.
fn react_to_prize_taken(frame: &Frame, id: PlayerId, from: Option<PlayerId>, pos: crossy_multi_core::CoordPos, effects: &mut Effects) {
    let Some(entity) = player_entity(effects.players, id) else {
        return;
    };
    let color = entity.skin.color;
    rumble(effects, id);
    if let Some(from) = from {
        rumble(effects, from);
    }
    effects.visual_effects.screenshake();
    audio::play("join");
    let rand = FroggyRand::from_hash((id.0, frame.next.frame_id, "prize"));
    let particles = crate::entities::particles_config();
    for i in 0..particles.hop_dust_count * 3 {
        create_dust(rand.subrand(i), effects.dust, particles.hop_dust_offset, tile_centre(pos), color);
    }
}

// A tongue yanks a player: a puff of dust where they were, a rumble and a sound.
fn react_to_yank(frame: &Frame, id: PlayerId, from: crossy_multi_core::CoordPos, effects: &mut Effects) {
    rumble(effects, id);
    audio::play("push");
    let rand = FroggyRand::from_hash((id.0, frame.next.frame_id, "yank"));
    let particles = crate::entities::particles_config();
    for i in 0..particles.hop_dust_count {
        create_dust(rand.subrand(i), effects.dust, particles.hop_dust_offset, tile_centre(from), crate::WHITE);
    }
}

fn tile_centre(tile: crossy_multi_core::CoordPos) -> V2 {
    V2::new(tile.x as f32, tile.y as f32) * 8.0 + V2::new(4.0, 4.0)
}

// A player takes an outfit switcher's skin: their greeting in it, a shake, a flash and a sound. (The entity's skin
// follows the committed state: Client::tick.)
fn react_to_skin_change(id: PlayerId, skin: PlayerSkin, effects: &mut Effects) {
    effects.visual_effects.screenshake();
    effects.visual_effects.whiteout();
    audio::play("car");
    if let Some(entity) = player_entity(effects.players, id) {
        effects.big_text.trigger_dialogue(&crate::player_local::Skin::from_enum(skin), entity.pos * 8.0);
    }
}

// A new round's countdown, or back to the lobby: last round's dead drawn again, and the crowns shown afresh
// (PlayerLocal::reset).
fn reset_players(effects: &mut Effects) {
    for player in effects.players.inner.iter_mut() {
        player.reset();
    }
}
