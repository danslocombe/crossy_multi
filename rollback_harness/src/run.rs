use crossy_rollback::crossy_multi_core::bot::{Bot, BotParams, BotSearch};
use crossy_rollback::crossy_multi_core::crossy_ruleset::{AliveState, CrossyRulesetFST, GameConfig};
use crossy_rollback::crossy_multi_core::map::Map;
use crossy_rollback::crossy_multi_core::player::MoveState;
use crossy_rollback::crossy_multi_core::sim::Sim;
use crossy_rollback::crossy_multi_core::{CoordPos, GameState, Input, PlayerId, PlayerInputs, Pos};
use crossy_rollback::{checksum, ConfirmedInputs, Message, PeerId, PeerInput, ReactionCursor, Roster, Session, SessionConfig, SessionStats, COORDINATOR, MAX_LOCAL_PLAYERS};

use crate::net::{FakeNet, NetStats, Packet, NS_PER_MS};
use crate::rng;
use crate::scenario::{InputMode, Scenario};

// A peer's game loop runs at 60 a second (by its own clock: see Scenario::drift_ppm).
const UPDATE_NS : u64 = 16_666_667;

// After a machine joins or stops, this long for the session to take it in or remove it (on top of the disconnect
// timeout) before the end of the run, or it isn't checked.
const SETTLE_MS : u32 = 3000;

#[derive(Debug, Clone, Default)]
pub struct PeerReport {
    pub stats : SessionStats,
    pub frame : u32,
    pub confirmed : u32,
    // Updates run, and missed while frozen.
    pub updates : u32,
    pub missed : u32,
    // The most updates in a row that didn't advance (stalled or waiting).
    pub longest_stall : u32,
    pub messages : u64,
    pub bytes : u64,
    // A joining peer was welcomed; the peer is out of the session (removed, or lost the coordinator); the scenario
    // stopped it.
    pub joined : bool,
    pub removed : bool,
    pub stopped : bool,
    // The last frame whose checksum matched the reference.
    pub checked_to : u32,
    // Frames that had every input (the session's committed frame, which a client shows outcomes from) whose state
    // was different by the time they were confirmed. Only a peer being removed can do that.
    pub committed_changed : u32,
    // What a player at this peer would have seen change when a rollback replaced the frame on screen: updates
    // where anything about the players changed, and how many players moved (were somewhere else, or headed
    // somewhere else), died that hadn't, or came back to life.
    pub seen : SeenCorrections,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SeenCorrections {
    pub updates : u32,
    // Other peers' players (a hop arriving late: shown partway through it), and this peer's own (pushed by
    // someone it didn't know had moved: the ones that feel wrong).
    pub moved_others : u32,
    pub moved_own : u32,
    pub deaths : u32,
    pub undone_deaths : u32,
    // The round shown ending (cooldown, or a game won) and then not, or the other way round: a winner
    // announcement drawn from the predicted state flashes up and goes.
    pub round_ends_undone : u32,
    pub round_ends_appeared : u32,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub scenario : Scenario,
    pub failure : Option<String>,
    pub peers : Vec<PeerReport>,
    pub net : NetStats,
    // Frames of the reference run, and how many of them every peer still running confirmed and matched.
    pub reference_frames : u32,
    pub checked_frames : u32,
    // What happened in the game (the reference run), to see that there was something to get wrong.
    pub rounds : u32,
    pub deaths : u32,
    pub pushes : u32,
    pub joins : u32,
    pub leaves : u32,
}

impl Report {
    pub fn passed(&self) -> bool {
        self.failure.is_none()
    }

    // A run that panicked: nothing to report but the panic.
    pub fn panicked(scenario : &Scenario, message : String) -> Self {
        Self {
            scenario : scenario.clone(),
            failure : Some(format!("panicked: {}", message)),
            peers : Vec::new(),
            net : NetStats::default(),
            reference_frames : 0,
            checked_frames : 0,
            rounds : 0,
            deaths : 0,
            pushes : 0,
            joins : 0,
            leaves : 0,
        }
    }

    pub fn format(&self) -> String {
        let mut text = String::new();
        let result = if self.passed() { "PASS" } else { "FAIL" };
        text.push_str(&format!("{} {}  {}\n", result, self.scenario.name, self.scenario.summary()));
        text.push_str(&format!("  frames: reference {}, matched on every peer still in {}; rounds {}, deaths {}, pushes {}, players joined {}, left {}\n",
            self.reference_frames, self.checked_frames, self.rounds, self.deaths, self.pushes, self.joins, self.leaves));
        for (i, peer) in self.peers.iter().enumerate() {
            let s = &peer.stats;
            let mean_rollback = if s.rollbacks > 0 { s.rolled_back_frames as f32 / s.rollbacks as f32 } else { 0.0 };
            let mean_bytes = if peer.messages > 0 { peer.bytes as f32 / peer.messages as f32 } else { 0.0 };
            let mut status = String::new();
            if self.scenario.join_ms(i).is_some() {
                status.push_str(if peer.joined { " joined" } else { " never joined" });
            }
            if peer.stopped {
                status.push_str(" stopped");
            }
            if peer.removed {
                status.push_str(" out");
            }
            text.push_str(&format!(
                "  peer {}:{} updates {} (missed {}), frame {}, confirmed {} | rollbacks {} (mean {:.1}, max {}), caught up {} | stalled {}, waited {}, longest {} | {} msgs of {:.1} B\n",
                i, status, peer.updates, peer.missed, peer.frame, peer.confirmed, s.rollbacks, mean_rollback, s.max_rollback,
                s.caught_up, s.stalled, s.waited, peer.longest_stall, peer.messages, mean_bytes));
            text.push_str(&format!(
                "          seen corrections: {} (others moved {}, own moved {}, deaths {}, deaths undone {}, round ends undone {}, round ends appeared {}) | committed frames that changed {}\n",
                peer.seen.updates, peer.seen.moved_others, peer.seen.moved_own, peer.seen.deaths, peer.seen.undone_deaths,
                peer.seen.round_ends_undone, peer.seen.round_ends_appeared, peer.committed_changed));
        }
        text.push_str(&format!("  net: sent {}, lost {}, duplicated {}, arrived before start {}\n",
            self.net.sent, self.net.lost, self.net.duplicated, self.net.unheard));
        if let Some(failure) = &self.failure {
            text.push_str("  failure: ");
            text.push_str(failure);
            text.push('\n');
        }
        text
    }
}

// The founders' players by the start line in the lobby; with bypass_lobby the round's countdown starts at once.
pub fn start_state(roster : &Roster, founders : &[PeerId]) -> GameState {
    let mut config = GameConfig::default();
    config.bypass_lobby = true;
    let mut state = GameState::new(config);
    let mut x = 4;
    for founder in founders {
        for slot in roster.peers[founder.0 as usize].iter() {
            if let Some(player_id) = slot {
                state = state.add_player(*player_id, Pos::Coord(CoordPos::new(x, 12)));
                x += 1;
            }
        }
    }
    state
}

fn ms_to_ns(ms : u32) -> u64 {
    ms as u64 * NS_PER_MS
}

pub fn run(scenario : &Scenario) -> Report {
    let peer_count = scenario.peers;
    let roster = Roster::simple(peer_count, scenario.players_per_peer);
    let mut founders = Vec::new();
    for p in 0..peer_count {
        if scenario.join_ms(p).is_none() {
            founders.push(PeerId(p as u8));
        }
    }
    let start = start_state(&roster, &founders);

    let mut sessions = Vec::with_capacity(peer_count);
    let mut drivers = Vec::with_capacity(peer_count);
    for p in 0..peer_count {
        let mut config = SessionConfig::new(PeerId(p as u8), roster.clone());
        config.max_prediction = scenario.max_prediction;
        config.input_delay = scenario.input_delay;
        config.time_sync = scenario.time_sync;
        config.checksum_interval = 1;
        config.record_inputs = true;
        config.disconnect_timeout = (scenario.disconnect_timeout_ms as u64 * 60 / 1000) as u32;
        if scenario.join_ms(p).is_some() {
            sessions.push(Session::join(config, scenario.map_seed));
        }
        else {
            sessions.push(Session::new(config, start.clone(), scenario.map_seed, &founders));
        }
        drivers.push(Driver::new(scenario, &roster, p));
    }

    let mut checker = Checker::new(&start, scenario.map_seed);
    let mut net = FakeNet::new(rng::hash(scenario.net_seed, 0x6e65_7477_6f72_6b, 0));
    let mut reports = vec![PeerReport::default(); peer_count];
    let mut stall_runs = vec![0u32; peer_count];
    // Each peer's committed frames as they were first seen, (frame, checksum), until they're confirmed.
    let mut committed_seen : Vec<Vec<(u32, u64)>> = vec![Vec::new(); peer_count];
    // What each peer's committed reactions would see (docs/reactions.md): the cursor (from when it's in the session)
    // and the events on the frame pairs it gave, (frame, kind, player).
    let mut cursors : Vec<Option<ReactionCursor>> = vec![None; peer_count];
    let mut reacted : Vec<Vec<(u32, u8, u8)>> = vec![Vec::new(); peer_count];

    let mut started_at = Vec::with_capacity(peer_count);
    let mut stops_at = Vec::with_capacity(peer_count);
    let mut next_update = Vec::with_capacity(peer_count);
    let mut interval = Vec::with_capacity(peer_count);
    for p in 0..peer_count {
        let start_ns = match scenario.join_ms(p) {
            Some(ms) => ms_to_ns(ms),
            None => p as u64 * ms_to_ns(scenario.start_spread_ms),
        };
        started_at.push(start_ns);
        next_update.push(start_ns);
        stops_at.push(match scenario.leave_ms(p) {
            Some(ms) => ms_to_ns(ms),
            None => u64::MAX,
        });
        // A fast clock (positive drift) runs its updates closer together.
        let drift = if p % 2 == 0 { scenario.drift_ppm as i64 } else { -(scenario.drift_ppm as i64) };
        interval.push((UPDATE_NS as i64 * (1_000_000 - drift) / 1_000_000) as u64);
    }
    let end = scenario.seconds as u64 * 1_000_000_000;

    let mut packets : Vec<Packet> = Vec::new();
    let mut outgoing = Vec::new();
    let mut confirmed_inputs = Vec::new();
    let mut confirmed_sums = Vec::new();

    loop {
        // The peer due next (the lowest id on a tie).
        let mut p = 0;
        for i in 1..peer_count {
            if next_update[i] < next_update[p] {
                p = i;
            }
        }
        let now = next_update[p];
        if now >= end {
            break;
        }
        next_update[p] += interval[p];

        // Stopped for good, or frozen: no update and nothing received (it queues), and no catching up after.
        if now >= stops_at[p] {
            reports[p].stopped = true;
            next_update[p] = u64::MAX;
            continue;
        }
        if is_frozen(scenario, p, now) {
            reports[p].missed += 1;
            continue;
        }

        net.take_arrived(p, now, started_at[p], &mut packets);
        for packet in packets.drain(..) {
            match Message::decode(&packet.bytes) {
                Some(message) => sessions[p].receive(&message),
                None => checker.fail(format!("peer {} couldn't decode a message from peer {}", p, packet.from)),
            }
        }

        let input = drivers[p].input(scenario, reports[p].updates, &sessions[p]);
        let shown = sessions[p].state().clone();
        let result = sessions[p].update(input);
        if result.rolled_back > 0 {
            if let Some(corrected) = sessions[p].state_at(shown.frame_id) {
                count_seen(&shown, corrected, &roster.peers[p], &mut reports[p].seen);
            }
        }
        reports[p].updates += 1;
        if result.advanced {
            stall_runs[p] = 0;
        }
        else if sessions[p].is_joined() && !sessions[p].is_removed() {
            stall_runs[p] += 1;
            reports[p].longest_stall = reports[p].longest_stall.max(stall_runs[p]);
        }

        sessions[p].drain_outgoing(&mut outgoing);
        for (to, message) in outgoing.drain(..) {
            let mut bytes = Vec::new();
            message.encode(&mut bytes);
            reports[p].messages += 1;
            reports[p].bytes += bytes.len() as u64;
            net.send(scenario, now, p, to.0 as usize, bytes);
        }

        sessions[p].drain_confirmed_inputs(&mut confirmed_inputs);
        for confirmed in confirmed_inputs.drain(..) {
            checker.add_inputs(p, &confirmed);
        }
        sessions[p].drain_confirmed(&mut confirmed_sums);
        let committed = sessions[p].committed_frame();
        if sessions[p].is_joined() && !sessions[p].is_removed() {
            if cursors[p].is_none() {
                cursors[p] = Some(ReactionCursor::new(committed));
            }
            if let Some(cursor) = cursors[p].as_mut() {
                for f in cursor.committed_frames(committed) {
                    if let (Some(prev), Some(next)) = (sessions[p].state_at(f - 1), sessions[p].state_at(f)) {
                        frame_events(prev, next, &mut reacted[p]);
                    }
                }
            }
        }

        let newest_seen = match committed_seen[p].last() {
            Some(&(frame, _)) => frame,
            None => sessions[p].confirmed_frame(),
        };
        if committed > newest_seen {
            if let Some(state) = sessions[p].state_at(committed) {
                committed_seen[p].push((committed, checksum(state)));
            }
        }
        for (frame, sum) in confirmed_sums.iter() {
            while !committed_seen[p].is_empty() && committed_seen[p][0].0 <= *frame {
                let (seen_frame, seen_sum) = committed_seen[p].remove(0);
                if seen_frame == *frame && seen_sum != *sum {
                    reports[p].committed_changed += 1;
                }
            }
        }
        for (frame, sum) in confirmed_sums.drain(..) {
            if checker.check(p, frame, sum, &sessions[p]) {
                reports[p].checked_to = frame;
            }
        }

        if checker.failure.is_some() {
            break;
        }
    }

    for p in 0..peer_count {
        reports[p].stats = sessions[p].stats.clone();
        reports[p].frame = sessions[p].frame();
        reports[p].confirmed = sessions[p].confirmed_frame();
        reports[p].joined = sessions[p].is_joined();
        reports[p].removed = sessions[p].is_removed();
    }

    check_peers(scenario, &sessions, &reports, &mut checker);
    check_reactions(&cursors, &reacted, &mut checker);

    // How far every peer still in got checked (a joiner's checks start where it joined, at a frame others checked).
    let mut checked_frames = u32::MAX;
    for p in 0..peer_count {
        if !reports[p].stopped && !reports[p].removed && reports[p].joined {
            checked_frames = checked_frames.min(reports[p].checked_to.saturating_sub(start.frame_id));
        }
    }

    Report {
        scenario : scenario.clone(),
        failure : checker.failure,
        peers : reports,
        net : net.stats,
        reference_frames : checker.inputs.len() as u32,
        checked_frames,
        rounds : checker.rounds,
        deaths : checker.deaths,
        pushes : checker.pushes,
        joins : checker.joins,
        leaves : checker.leaves,
    }
}

// What the sessions should have ended up as: nobody desynced or rolled back past the history; every peer still
// running kept up; peers that joined got in and peers that stopped (or froze past the timeout) got removed, in time.
fn check_peers(scenario : &Scenario, sessions : &[Session], reports : &[PeerReport], checker : &mut Checker) {
    let peer_count = scenario.peers;
    let coordinator = &sessions[COORDINATOR.0 as usize];

    let mut min_founder_updates = u32::MAX;
    for p in 0..peer_count {
        if scenario.join_ms(p).is_none() && !reports[p].stopped && !reports[p].removed {
            min_founder_updates = min_founder_updates.min(reports[p].updates);
        }
    }

    for p in 0..peer_count {
        let report = &reports[p];
        let stats = &report.stats;
        if stats.desyncs > 0 {
            checker.fail(format!("peer {} saw {} desyncs, the first {:?}", p, stats.desyncs, stats.first_desync));
        }
        if stats.max_rollback > sessions[p].config.history {
            checker.fail(format!("peer {} rolled back {} frames, past its history", p, stats.max_rollback));
        }

        // Peers that stop, or freeze past the timeout, are removed. No one else is.
        let mut should_go = false;
        if let Some(ms) = scenario.leave_ms(p) {
            should_go = true;
            if has_time(scenario, ms) && !coordinator.lives()[p].is_removed() {
                checker.fail(format!("peer {} stopped at {}ms but the coordinator never removed it", p, ms));
            }
        }
        for freeze in scenario.freezes.iter() {
            if freeze.peer == p && freeze.len_ms > scenario.disconnect_timeout_ms {
                should_go = true;
            }
        }
        let gone = report.removed || coordinator.lives()[p].is_removed();
        if report.committed_changed > 0 && checker.leaves == 0 {
            checker.fail(format!("peer {} had {} committed frames change before they were confirmed (nobody left)", p, report.committed_changed));
        }
        if gone && !should_go {
            checker.fail(format!("peer {} was removed from the session", p));
        }

        if let Some(ms) = scenario.join_ms(p) {
            if has_time(scenario, ms) && !should_go && !report.joined {
                checker.fail(format!("peer {} started joining at {}ms but was never welcomed", p, ms));
            }
        }

        // Peers still in keep up: founders confirm frames for most of their updates, joiners get near the
        // coordinator.
        if report.stopped || gone || !report.joined {
            continue;
        }
        let progress = report.confirmed - checker.start.frame_id;
        if scenario.join_ms(p).is_none() {
            if (progress as f64) < scenario.min_progress * min_founder_updates as f64 {
                checker.fail(format!("peer {} confirmed only {} frames in {} updates of the slowest peer", p, progress, min_founder_updates));
            }
        }
        else if has_time(scenario, scenario.join_ms(p).unwrap_or(0)) && report.confirmed + 2 * sessions[p].config.history < coordinator.confirmed_frame() {
            checker.fail(format!("peer {} joined but confirmed only to frame {}, the coordinator {}", p, report.confirmed, coordinator.confirmed_frame()));
        }
    }
}

// The differences between the players as shown and as corrected at the same frame.
fn count_seen(shown : &GameState, corrected : &GameState, own : &[Option<PlayerId>; MAX_LOCAL_PLAYERS], seen : &mut SeenCorrections) {
    let mut any = false;
    for (id, player) in shown.player_states.iter() {
        let Some(other) = corrected.player_states.get(id) else {
            continue;
        };
        if player.pos != other.pos || move_target(player) != move_target(other) {
            if own.contains(&Some(id)) {
                seen.moved_own += 1;
            }
            else {
                seen.moved_others += 1;
            }
            any = true;
        }
        let was = shown.rules_state.fst.get_player_alive(id);
        let now = corrected.rules_state.fst.get_player_alive(id);
        if was == AliveState::Alive && now == AliveState::Dead {
            seen.deaths += 1;
            any = true;
        }
        if was == AliveState::Dead && now == AliveState::Alive {
            seen.undone_deaths += 1;
            any = true;
        }
    }
    let was_over = round_is_over(&shown.rules_state.fst);
    let now_over = round_is_over(&corrected.rules_state.fst);
    if was_over && !now_over {
        seen.round_ends_undone += 1;
        any = true;
    }
    if !was_over && now_over {
        seen.round_ends_appeared += 1;
        any = true;
    }
    if any {
        seen.updates += 1;
    }
}

fn round_is_over(fst : &CrossyRulesetFST) -> bool {
    matches!(fst, CrossyRulesetFST::RoundCooldown(_) | CrossyRulesetFST::EndWinner(_) | CrossyRulesetFST::EndAllLeft(_))
}

fn move_target(player : &crossy_rollback::crossy_multi_core::player::PlayerState) -> Option<Pos> {
    match player.move_state {
        MoveState::Moving(moving) => Some(moving.target),
        MoveState::Stationary => None,
    }
}

// Event kinds for reactions.
const EVENT_HOP : u8 = 1;
const EVENT_DEATH : u8 = 2;
const EVENT_ROUND_END : u8 = 3;

// What a client's reactions react to between two consecutive frames (windows/src/reactions.rs diffs the same):
// hops starting, deaths, the round's last moments starting. (next's frame, kind, player).
fn frame_events(prev : &GameState, next : &GameState, events : &mut Vec<(u32, u8, u8)>) {
    for (id, player) in next.player_states.iter() {
        if let (MoveState::Moving(_), Some(before)) = (player.move_state, prev.player_states.get(id)) {
            if matches!(before.move_state, MoveState::Stationary) {
                events.push((next.frame_id, EVENT_HOP, id.0));
            }
        }
        if prev.rules_state.fst.get_player_alive(id) == AliveState::Alive && next.rules_state.fst.get_player_alive(id) == AliveState::Dead {
            events.push((next.frame_id, EVENT_DEATH, id.0));
        }
    }
    if let (CrossyRulesetFST::Round(_), CrossyRulesetFST::RoundCooldown(_)) = (&prev.rules_state.fst, &next.rules_state.fst) {
        events.push((next.frame_id, EVENT_ROUND_END, 0));
    }
}

// Every peer's committed reactions saw exactly the reference run's events over the frames they covered, once each, in
// order (unless someone left: removing a peer can change a committed frame).
fn check_reactions(cursors : &[Option<ReactionCursor>], reacted : &[Vec<(u32, u8, u8)>], checker : &mut Checker) {
    if checker.failure.is_some() || checker.leaves > 0 {
        return;
    }
    let reference_end = checker.start.frame_id + checker.inputs.len() as u32;
    for p in 0..cursors.len() {
        let Some(cursor) = cursors[p] else {
            continue;
        };
        let mut from = reference_end;
        if let Some(first) = reacted[p].first() {
            from = first.0;
        }
        let to = cursor.reacted_to().min(reference_end);

        let mut expected = Vec::new();
        for event in checker.events.iter() {
            if event.0 >= from && event.0 <= to {
                expected.push(*event);
            }
        }
        let mut got = Vec::new();
        for event in reacted[p].iter() {
            if event.0 <= to {
                got.push(*event);
            }
        }
        if got != expected {
            let mut first = 0;
            while first < got.len() && first < expected.len() && got[first] == expected[first] {
                first += 1;
            }
            checker.fail(format!("peer {}'s committed reactions differ from the reference: event {} is {:?}, expected {:?}",
                p, first, got.get(first), expected.get(first)));
        }
    }
}

// Whether something that happens at `ms` leaves the session time to deal with it before the end.
fn has_time(scenario : &Scenario, ms : u32) -> bool {
    ms + scenario.disconnect_timeout_ms + SETTLE_MS < scenario.seconds * 1000
}

fn is_frozen(scenario : &Scenario, peer : usize, now : u64) -> bool {
    for freeze in scenario.freezes.iter() {
        let start = ms_to_ns(freeze.at_ms);
        if freeze.peer == peer && now >= start && now < start + ms_to_ns(freeze.len_ms) {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone, Copy)]
enum Slot {
    Empty,
    // Index into Driver::bots.
    Bot(usize),
    Random(PlayerId),
}

// Presses the buttons for one peer's players.
struct Driver {
    search : BotSearch,
    bots : Vec<Bot>,
    slots : [Slot; MAX_LOCAL_PLAYERS],
}

impl Driver {
    fn new(scenario : &Scenario, roster : &Roster, peer : usize) -> Self {
        let mut bots = Vec::new();
        let mut slots = [Slot::Empty; MAX_LOCAL_PLAYERS];
        for slot in 0..MAX_LOCAL_PLAYERS {
            if let Some(player_id) = roster.peers[peer][slot] {
                let is_bot = match scenario.inputs {
                    InputMode::Bots => true,
                    InputMode::Random => false,
                    InputMode::Mixed => player_id.0 % 2 == 0,
                };
                if is_bot {
                    slots[slot] = Slot::Bot(bots.len());
                    bots.push(Bot::new(player_id, BotParams::default()));
                }
                else {
                    slots[slot] = Slot::Random(player_id);
                }
            }
        }

        Self {
            search : BotSearch::new(),
            bots,
            slots,
        }
    }

    // This update's presses: bots think from the peer's current (predicted) state, as they would in the game.
    fn input(&mut self, scenario : &Scenario, update : u32, session : &Session) -> PeerInput {
        let mut input = PeerInput::default();
        for slot in 0..MAX_LOCAL_PLAYERS {
            input.inputs[slot] = match self.slots[slot] {
                Slot::Empty => Input::None,
                Slot::Bot(i) => self.search.think(&mut self.bots[i], session.state(), session.map()),
                Slot::Random(player_id) => random_press(scenario, player_id, update),
            };
        }
        input
    }
}

fn random_press(scenario : &Scenario, player_id : PlayerId, update : u32) -> Input {
    let seed = rng::hash(scenario.net_seed, 0x7072_6573_73, player_id.0 as u64);
    if rng::hash_unit(seed, update as u64, 0) >= scenario.press_rate {
        return Input::None;
    }
    match rng::hash(seed, update as u64, 1) % 10 {
        0..=4 => Input::Up,
        5 | 6 => Input::Left,
        7 | 8 => Input::Right,
        _ => Input::Down,
    }
}

// The reference run: the start state simulated with the confirmed inputs. Every peer must confirm the same inputs
// for each frame, and the same state after it.
struct Checker {
    start : GameState,
    map_seed : u32,
    reference : Sim,
    // inputs[i]: frame start + 1 + i's. sums[i]: the reference's checksum after frame start + i.
    inputs : Vec<PlayerInputs>,
    sums : Vec<u64>,
    failure : Option<String>,
    // The reference run's reaction events, (frame, kind, player) (frame_events).
    events : Vec<(u32, u8, u8)>,
    rounds : u32,
    deaths : u32,
    pushes : u32,
    joins : u32,
    leaves : u32,
}

impl Checker {
    fn new(start : &GameState, map_seed : u32) -> Self {
        let reference = Sim::new(start.clone(), Map::exact_seed(map_seed));
        Self {
            start : start.clone(),
            map_seed,
            sums : vec![checksum(&reference.state)],
            reference,
            inputs : Vec::new(),
            failure : None,
            events : Vec::new(),
            rounds : 0,
            deaths : 0,
            pushes : 0,
            joins : 0,
            leaves : 0,
        }
    }

    fn fail(&mut self, failure : String) {
        if self.failure.is_none() {
            self.failure = Some(failure);
        }
    }

    fn add_inputs(&mut self, peer : usize, confirmed : &ConfirmedInputs) {
        if self.failure.is_some() {
            return;
        }

        let index = (confirmed.frame - self.start.frame_id - 1) as usize;
        if index < self.inputs.len() {
            if self.inputs[index] != confirmed.inputs {
                let failure = format!("peer {} confirmed different inputs for frame {}: {:?}, others {:?}",
                    peer, confirmed.frame, confirmed.inputs, self.inputs[index]);
                self.fail(failure);
            }
            return;
        }
        if index > self.inputs.len() {
            let failure = format!("peer {} confirmed frame {} before anyone confirmed frame {}", peer, confirmed.frame, self.start.frame_id + 1 + self.inputs.len() as u32);
            self.fail(failure);
            return;
        }

        let before = self.reference.state.clone();
        self.inputs.push(confirmed.inputs.clone());
        self.reference.tick(confirmed.inputs.clone());
        self.sums.push(checksum(&self.reference.state));
        frame_events(&before, &self.reference.state, &mut self.events);
        self.count_events(&before, &confirmed.inputs);
    }

    // Whether the peer's checksum for the frame matches the reference.
    fn check(&mut self, peer : usize, frame : u32, sum : u64, session : &Session) -> bool {
        if self.failure.is_some() {
            return false;
        }

        let index = (frame - self.start.frame_id) as usize;
        match self.sums.get(index) {
            Some(reference_sum) => {
                if *reference_sum == sum {
                    return true;
                }
                let reference = self.reference_state_at(frame);
                let diff = match session.state_at(frame) {
                    Some(state) => diff_states(&reference, state),
                    None => "(the peer's state is no longer kept)".to_owned(),
                };
                self.fail(format!("peer {}'s state after frame {} differs from the reference:\n{}", peer, frame, diff));
            }
            None => self.fail(format!("peer {} checksummed frame {} with no confirmed inputs", peer, frame)),
        }
        false
    }

    fn reference_state_at(&self, frame : u32) -> GameState {
        let mut sim = Sim::new(self.start.clone(), Map::exact_seed(self.map_seed));
        while sim.state.frame_id < frame {
            let index = (sim.state.frame_id - self.start.frame_id) as usize;
            sim.tick(self.inputs[index].clone());
        }
        sim.state
    }

    fn count_events(&mut self, before : &GameState, inputs : &PlayerInputs) {
        self.joins += inputs.joins.len() as u32;
        self.leaves += inputs.leaves.len() as u32;

        let after = &self.reference.state;
        if after.get_round_id() != before.get_round_id() && after.get_round_id() != 0 {
            self.rounds += 1;
        }
        for id in before.player_states.valid_ids() {
            if before.rules_state.fst.get_player_alive(id) == AliveState::Alive && after.rules_state.fst.get_player_alive(id) == AliveState::Dead {
                self.deaths += 1;
            }
        }
        for (_, player) in after.player_states.iter() {
            if let MoveState::Moving(moving) = player.move_state {
                if moving.push_info.pushed_by.is_some() && moving.push_info.push_start_frame_id == after.frame_id {
                    self.pushes += 1;
                }
            }
        }
    }
}

// The first lines that differ between the two states' debug printouts, with some around them.
fn diff_states(reference : &GameState, peer : &GameState) -> String {
    let a = format!("{:#?}", reference);
    let b = format!("{:#?}", peer);
    let a_lines : Vec<&str> = a.lines().collect();
    let b_lines : Vec<&str> = b.lines().collect();

    let mut first = 0;
    while first < a_lines.len() && first < b_lines.len() && a_lines[first] == b_lines[first] {
        first += 1;
    }

    let from = first.saturating_sub(8);
    let mut text = String::new();
    text.push_str(&format!("    reference, from line {}:\n", from + 1));
    for line in a_lines.iter().skip(from).take(16) {
        text.push_str(&format!("      {}\n", line));
    }
    text.push_str(&format!("    peer, from line {}:\n", from + 1));
    for line in b_lines.iter().skip(from).take(16) {
        text.push_str(&format!("      {}\n", line));
    }
    text
}
