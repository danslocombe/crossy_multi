use crossy_rollback::crossy_multi_core::crossy_ruleset::{CrossyRulesetFST, GameConfig};
use crossy_rollback::crossy_multi_core::map::Map;
use crossy_rollback::crossy_multi_core::player::{MoveState, PlayState};
use crossy_rollback::crossy_multi_core::sim::Sim;
use crossy_rollback::crossy_multi_core::events::Event;
use crossy_rollback::crossy_multi_core::{GameState, PlayerId, PlayerInputs, Pos};
use crossy_rollback::{checksum, ConfirmedInputs, NetPeer, PeerId, ReactionCursor, Session, SessionConfig, SessionStats, COORDINATOR, MAX_LOCAL_PLAYERS};

use crate::driver::{peer_players, Driver};
use crate::net::{FakeNet, NetStats, Packet, NS_PER_MS};
use crate::rng;
use crate::scenario::{Phase, Scenario, PHASES, PHASE_COUNT};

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
    // When a joining peer started, and when the scenario stopped it (ms from the start; None: not yet).
    pub join_ms : Option<u32>,
    pub stop_ms : Option<u32>,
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

#[derive(Debug, Clone, Default)]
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
    // Players gone with their machine (the session removing it).
    pub leaves : u32,
    // Games won, returns to the lobby, players drowned in the lobby (out of the game until they join again), skins
    // taken from outfit switchers, joins turned away (the game was full).
    pub games : u32,
    pub back_to_lobby : u32,
    pub drowned : u32,
    pub skins : u32,
    pub refused : u32,
    // Players joining, and leaving with their machine, by the phase the game was in (Phase::index; Lobby is any lobby).
    pub joins_in : [u32; PHASE_COUNT],
    pub leaves_in : [u32; PHASE_COUNT],
    // Joins and leaves that waited for a phase that never came.
    pub missed : Vec<String>,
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
            ..Default::default()
        }
    }

    pub fn format(&self) -> String {
        let mut text = String::new();
        let result = if self.passed() { "PASS" } else { "FAIL" };
        text.push_str(&format!("{} {}  {}\n", result, self.scenario.name, self.scenario.summary()));
        text.push_str(&format!("  frames: reference {}, matched on every peer still in {}; rounds {}, deaths {}, pushes {}, players joined {}, left {}\n",
            self.reference_frames, self.checked_frames, self.rounds, self.deaths, self.pushes, self.joins, self.leaves));
        text.push_str(&format!("  game: games won {}, back to the lobby {}, drowned in the lobby {}, skins switched {}, joins turned away {}\n",
            self.games, self.back_to_lobby, self.drowned, self.skins, self.refused));
        text.push_str(&format!("  by phase: joined {}; left {}\n", phase_counts(&self.joins_in), phase_counts(&self.leaves_in)));
        if !self.missed.is_empty() {
            text.push_str(&format!("  never happened: {}\n", self.missed.join(", ")));
        }
        for (i, peer) in self.peers.iter().enumerate() {
            let s = &peer.stats;
            let mean_rollback = if s.rollbacks > 0 { s.rolled_back_frames as f32 / s.rollbacks as f32 } else { 0.0 };
            let mean_bytes = if peer.messages > 0 { peer.bytes as f32 / peer.messages as f32 } else { 0.0 };
            let mut status = String::new();
            if self.scenario.join_event(i).is_some() {
                match (peer.joined, peer.join_ms) {
                    (true, Some(ms)) => status.push_str(&format!(" joined (from {}ms)", ms)),
                    (false, Some(ms)) => status.push_str(&format!(" never joined (from {}ms)", ms)),
                    _ => status.push_str(" never started"),
                }
            }
            if peer.stopped {
                match peer.stop_ms {
                    Some(ms) => status.push_str(&format!(" stopped at {}ms", ms)),
                    None => status.push_str(" stopped"),
                }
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

// The counts for each phase that has any, on one line: "lobby 3 winner 1".
pub fn phase_counts(counts : &[u32; PHASE_COUNT]) -> String {
    let mut parts = Vec::new();
    for phase in PHASES {
        if counts[phase.index()] > 0 {
            parts.push(format!("{} {}", phase.name(), counts[phase.index()]));
        }
    }
    if parts.is_empty() {
        return "none".to_owned();
    }
    parts.join(" ")
}

pub fn phase_of(fst : &CrossyRulesetFST) -> Phase {
    match fst {
        CrossyRulesetFST::Lobby { .. } => Phase::Lobby,
        CrossyRulesetFST::RoundWarmup(_) => Phase::Warmup,
        CrossyRulesetFST::Round(_) => Phase::Round,
        CrossyRulesetFST::RoundCooldown(_) => Phase::Cooldown,
        CrossyRulesetFST::EndWinner(_) => Phase::Winner,
        CrossyRulesetFST::EndAllLeft(_) => Phase::AllLeft,
        CrossyRulesetFST::FliesWarmup(_) | CrossyRulesetFST::Flies(_) | CrossyRulesetFST::FliesEnd(_) => Phase::Flies,
    }
}

// The lobby, empty: every peer's players join by asking (Driver). With `lobby` they have to board the raft to start
// the game; without, the round's countdown starts once there are enough (bypass_lobby).
pub fn start_state(scenario : &Scenario) -> GameState {
    let mut config = GameConfig::default();
    config.bypass_lobby = !scenario.lobby;
    config.required_win_count = scenario.wins;
    GameState::new(config)
}

fn ms_to_ns(ms : u32) -> u64 {
    ms as u64 * NS_PER_MS
}

pub fn run(scenario : &Scenario) -> Report {
    let peer_count = scenario.peers;
    let mut founders = Vec::new();
    for p in 0..peer_count {
        if scenario.join_event(p).is_none() {
            founders.push(PeerId(p as u8));
        }
    }
    let start = start_state(scenario);

    let mut peers = Vec::with_capacity(peer_count);
    let mut drivers = Vec::with_capacity(peer_count);
    for p in 0..peer_count {
        let mut config = SessionConfig::new(PeerId(p as u8), peer_count);
        config.max_prediction = scenario.max_prediction;
        config.input_delay = scenario.input_delay;
        config.time_sync = scenario.time_sync;
        config.checksum_interval = 1;
        config.record_for_tests = true;
        config.disconnect_timeout = (scenario.disconnect_timeout_ms as u64 * 60 / 1000) as u32;
        if scenario.join_event(p).is_some() {
            peers.push(NetPeer::join(config, scenario.map_seed));
        }
        else {
            peers.push(NetPeer::new(config, start.clone(), scenario.map_seed, &founders));
        }
        drivers.push(Driver::new(scenario, p));
    }

    let mut checker = Checker::new(&start, scenario.map_seed);
    let mut net = FakeNet::new(rng::hash(scenario.net_seed, 0x6e65_7477_6f72_6b, 0));
    let mut reports = vec![PeerReport::default(); peer_count];
    let mut stall_runs = vec![0u32; peer_count];
    // Each peer's committed frames as they were first seen, (frame, checksum), until they're confirmed.
    let mut committed_seen : Vec<Vec<(u32, u64)>> = vec![Vec::new(); peer_count];
    // What each peer's committed reactions would see (docs/reactions.md): the cursor (from when it's in the session)
    // and the events of the frames it gave, (frame, event).
    let mut cursors : Vec<Option<ReactionCursor>> = vec![None; peer_count];
    let mut reacted : Vec<Vec<(u32, Event)>> = vec![Vec::new(); peer_count];

    // When each peer starts (a joiner: when it joins) and stops for good, in ns. u64::MAX: never, or waiting for a
    // phase (trigger_phase).
    let mut started_at = Vec::with_capacity(peer_count);
    let mut stops_at = Vec::with_capacity(peer_count);
    let mut next_update = Vec::with_capacity(peer_count);
    let mut interval = Vec::with_capacity(peer_count);
    for p in 0..peer_count {
        let start_ns = match scenario.join_event(p) {
            Some(join) => match join.after {
                Some(_) => u64::MAX,
                None => ms_to_ns(join.at_ms),
            },
            None => p as u64 * ms_to_ns(scenario.start_spread_ms),
        };
        started_at.push(start_ns);
        next_update.push(start_ns);
        let mut stop_ns = u64::MAX;
        if let Some(leave) = scenario.leave_event(p) {
            if leave.after.is_none() {
                stop_ns = ms_to_ns(leave.at_ms);
            }
        }
        stops_at.push(stop_ns);
        // A fast clock (positive drift) runs its updates closer together.
        let drift = if p % 2 == 0 { scenario.drift_ppm as i64 } else { -(scenario.drift_ppm as i64) };
        interval.push((UPDATE_NS as i64 * (1_000_000 - drift) / 1_000_000) as u64);
    }
    let end = scenario.seconds as u64 * 1_000_000_000;

    // The coordinator's committed phase, and the phases it's been to (joins and leaves can wait for one).
    let mut phase = phase_of(&start.rules_state.fst);
    let mut reached = [false; PHASE_COUNT];

    let mut packets : Vec<Packet> = Vec::new();
    let mut outgoing = Vec::new();
    let mut gone = Vec::new();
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
            if !peers[p].receive(PeerId(packet.from as u8), &packet.bytes) {
                checker.fail(format!("peer {} couldn't take a message from peer {}", p, packet.from));
            }
        }

        let inputs = drivers[p].input(scenario, reports[p].updates, &peers[p]);
        let shown = peers[p].session.state().clone();
        let result = peers[p].update(&inputs, &mut gone);
        if let Some(failure) = drivers[p].check(&peers[p], &gone) {
            checker.fail(format!("peer {}: {}", p, failure));
        }
        if result.rolled_back > 0 {
            if let Some(corrected) = peers[p].session.state_at(shown.frame_id) {
                count_seen(&shown, corrected, &peer_players(scenario, p), &mut reports[p].seen);
            }
        }
        reports[p].updates += 1;
        if result.advanced {
            stall_runs[p] = 0;
        }
        else if peers[p].session.is_joined() && !peers[p].session.is_removed() {
            stall_runs[p] += 1;
            reports[p].longest_stall = reports[p].longest_stall.max(stall_runs[p]);
        }

        peers[p].drain_outgoing(&mut outgoing);
        for (to, bytes) in outgoing.drain(..) {
            reports[p].messages += 1;
            reports[p].bytes += bytes.len() as u64;
            net.send(scenario, now, p, to.0 as usize, bytes);
        }

        peers[p].session.drain_confirmed_inputs_for_tests(&mut confirmed_inputs);
        for confirmed in confirmed_inputs.drain(..) {
            checker.add_inputs(p, &confirmed);
        }
        peers[p].session.drain_confirmed_for_tests(&mut confirmed_sums);
        let committed = peers[p].session.committed_frame();
        if peers[p].session.is_joined() && !peers[p].session.is_removed() {
            if cursors[p].is_none() {
                cursors[p] = Some(ReactionCursor::new(committed));
            }
            if let Some(cursor) = cursors[p].as_mut() {
                for f in cursor.committed_frames(committed) {
                    if let Some(events) = peers[p].session.events_at(f) {
                        for event in events.iter() {
                            reacted[p].push((f, *event));
                        }
                    }
                }
            }
        }

        let newest_seen = match committed_seen[p].last() {
            Some(&(frame, _)) => frame,
            None => peers[p].session.confirmed_frame(),
        };
        if committed > newest_seen {
            if let Some(state) = peers[p].session.state_at(committed) {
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
            if checker.check(p, frame, sum, &peers[p].session) {
                reports[p].checked_to = frame;
            }
        }

        // Joins and leaves waiting for a phase: watched in the coordinator's committed state.
        if p == COORDINATOR.0 as usize && !peers[p].session.is_removed() {
            if let Some(state) = peers[p].session.state_at(committed) {
                let now_phase = phase_of(&state.rules_state.fst);
                if now_phase != phase {
                    phase = now_phase;
                    if !reached[phase.index()] {
                        reached[phase.index()] = true;
                        trigger_phase(scenario, phase, now, &mut started_at, &mut next_update, &mut stops_at);
                    }
                }
            }
        }

        if checker.failure.is_some() {
            break;
        }
    }

    for p in 0..peer_count {
        reports[p].stats = peers[p].session.stats.clone();
        reports[p].frame = peers[p].session.frame();
        reports[p].confirmed = peers[p].session.confirmed_frame();
        reports[p].joined = peers[p].session.is_joined();
        reports[p].removed = peers[p].session.is_removed();
        if started_at[p] != u64::MAX && scenario.join_event(p).is_some() {
            reports[p].join_ms = Some((started_at[p] / NS_PER_MS) as u32);
        }
        if stops_at[p] != u64::MAX && reports[p].stopped {
            reports[p].stop_ms = Some((stops_at[p] / NS_PER_MS) as u32);
        }
    }

    // Removing a peer can change committed frames (its inputs after the last that counts are dropped), even before
    // its players' leave is confirmed: the checks on committed frames hold only without one.
    let mut any_removed = false;
    for p in 0..peer_count {
        if peers[COORDINATOR.0 as usize].session.lives()[p].is_removed() {
            any_removed = true;
        }
    }
    check_peers(scenario, &peers, &reports, any_removed, &mut checker);
    if !any_removed {
        check_reactions(&cursors, &reacted, &mut checker);
    }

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
        games : checker.games,
        back_to_lobby : checker.back_to_lobby,
        drowned : checker.drowned,
        skins : checker.skins,
        refused : checker.refused,
        joins_in : checker.joins_in,
        leaves_in : checker.leaves_in,
        missed : missed_triggers(scenario, &reached),
    }
}

// The coordinator's committed state has got to `phase` for the first time, at `now`: the joins and leaves waiting for
// it are due their at_ms later.
fn trigger_phase(scenario : &Scenario, phase : Phase, now : u64, started_at : &mut [u64], next_update : &mut [u64], stops_at : &mut [u64]) {
    for join in scenario.joins.iter() {
        if join.after == Some(phase) {
            started_at[join.peer] = now + ms_to_ns(join.at_ms);
            next_update[join.peer] = started_at[join.peer];
        }
    }
    for leave in scenario.leaves.iter() {
        if leave.after == Some(phase) {
            stops_at[leave.peer] = now + ms_to_ns(leave.at_ms);
        }
    }
}

// Joins and leaves that waited for a phase the run never got to (the scenario's tests check the by-phase counts).
fn missed_triggers(scenario : &Scenario, reached : &[bool; PHASE_COUNT]) -> Vec<String> {
    let mut missed = Vec::new();
    for join in scenario.joins.iter() {
        if let Some(phase) = join.after {
            if !reached[phase.index()] {
                missed.push(format!("peer {}'s join (no {} phase)", join.peer, phase.name()));
            }
        }
    }
    for leave in scenario.leaves.iter() {
        if let Some(phase) = leave.after {
            if !reached[phase.index()] {
                missed.push(format!("peer {}'s leave (no {} phase)", leave.peer, phase.name()));
            }
        }
    }
    missed
}

// What the sessions should have ended up as: nobody desynced or rolled back past the history; every peer still
// running kept up; peers that joined got in and peers that stopped (or froze past the timeout) got removed, in time.
fn check_peers(scenario : &Scenario, peers : &[NetPeer], reports : &[PeerReport], any_removed : bool, checker : &mut Checker) {
    let peer_count = scenario.peers;
    let coordinator = &peers[COORDINATOR.0 as usize].session;

    let mut min_founder_updates = u32::MAX;
    for p in 0..peer_count {
        if scenario.join_event(p).is_none() && !reports[p].stopped && !reports[p].removed {
            min_founder_updates = min_founder_updates.min(reports[p].updates);
        }
    }

    for p in 0..peer_count {
        let report = &reports[p];
        let stats = &report.stats;
        if stats.desyncs > 0 {
            checker.fail(format!("peer {} saw {} desyncs, the first {:?}", p, stats.desyncs, stats.first_desync));
        }
        if stats.max_rollback > peers[p].session.config.history {
            checker.fail(format!("peer {} rolled back {} frames, past its history", p, stats.max_rollback));
        }

        // Peers that stop, or freeze past the timeout, are removed. No one else is, but for peers silent about as long
        // as the timeout (may_go): jitter and loss can stretch a silence past it.
        let mut should_go = false;
        if let Some(ms) = report.stop_ms {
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
        if report.committed_changed > 0 && !any_removed {
            checker.fail(format!("peer {} had {} committed frames change before they were confirmed (nobody was removed)", p, report.committed_changed));
        }
        if gone && !should_go && !may_go(scenario, p) {
            checker.fail(format!("peer {} was removed from the session", p));
        }

        if let Some(ms) = report.join_ms {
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
        if scenario.join_event(p).is_none() {
            if (progress as f64) < scenario.min_progress * min_founder_updates as f64 {
                checker.fail(format!("peer {} confirmed only {} frames in {} updates of the slowest peer", p, progress, min_founder_updates));
            }
        }
        else if has_time(scenario, report.join_ms.unwrap_or(0)) && report.confirmed + 2 * peers[p].session.config.history < coordinator.confirmed_frame() {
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
        if player.play == PlayState::Playing && other.play == PlayState::Out {
            seen.deaths += 1;
            any = true;
        }
        if player.play == PlayState::Out && other.play == PlayState::Playing {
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

// Every peer's committed reactions saw exactly the reference run's events (core's events.rs) over the frames they
// covered, once each, in order (only without a peer removed: that can change a committed frame).
fn check_reactions(cursors : &[Option<ReactionCursor>], reacted : &[Vec<(u32, Event)>], checker : &mut Checker) {
    if checker.failure.is_some() {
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

// Whether the coordinator can fairly remove a peer it was going to hear from: one silent, to the coordinator or to
// everyone, about as long as the disconnect timeout (within the jitter and a few lost messages). A founder that
// starts that late too: until it's heard from, it's as good as gone (the game's timeout is long for that).
fn may_go(scenario : &Scenario, peer : usize) -> bool {
    let margin = scenario.jitter_ms + 100;
    let timeout = scenario.disconnect_timeout_ms;
    if scenario.join_event(peer).is_none() && peer as u32 * scenario.start_spread_ms + scenario.delay_ms + margin >= timeout {
        return true;
    }
    for freeze in scenario.freezes.iter() {
        if freeze.peer == peer && freeze.len_ms + margin >= timeout {
            return true;
        }
    }
    for cut in scenario.cuts.iter() {
        let to_or_from_coordinator = (cut.from == peer && cut.to == COORDINATOR.0 as usize) || (cut.to == peer && cut.from == COORDINATOR.0 as usize);
        if to_or_from_coordinator && cut.len_ms + margin >= timeout {
            return true;
        }
    }
    for outage in scenario.outages.iter() {
        if outage.len_ms + margin >= timeout {
            return true;
        }
    }
    false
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
    // The reference run's events, (frame, event).
    events : Vec<(u32, Event)>,
    rounds : u32,
    deaths : u32,
    pushes : u32,
    joins : u32,
    leaves : u32,
    games : u32,
    back_to_lobby : u32,
    drowned : u32,
    skins : u32,
    refused : u32,
    joins_in : [u32; PHASE_COUNT],
    leaves_in : [u32; PHASE_COUNT],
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
            games : 0,
            back_to_lobby : 0,
            drowned : 0,
            skins : 0,
            refused : 0,
            joins_in : [0; PHASE_COUNT],
            leaves_in : [0; PHASE_COUNT],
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
        let mut frame_events = Vec::new();
        for event in self.reference.events.iter() {
            self.events.push((self.reference.state.frame_id, *event));
            frame_events.push(*event);
        }
        self.count_events(&before, &confirmed.inputs, &frame_events);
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

    fn count_events(&mut self, before : &GameState, inputs : &PlayerInputs, events : &[Event]) {
        // Joins and leaves go in at the start of the frame, in the phase it started in.
        let phase = phase_of(&before.rules_state.fst).index();
        let after = &self.reference.state;
        for join in inputs.joins.iter() {
            if !before.player_states.contains(join.player) && !after.player_states.contains(join.player) {
                self.refused += 1;
            }
        }
        for event in events.iter() {
            match event {
                Event::Joined { .. } => {
                    self.joins += 1;
                    self.joins_in[phase] += 1;
                }
                // With their machine, or drowned in the lobby.
                Event::Left { player } => {
                    if inputs.leaves.contains(player) {
                        self.leaves += 1;
                        self.leaves_in[phase] += 1;
                    }
                    else {
                        self.drowned += 1;
                    }
                }
                Event::GameWon { .. } => self.games += 1,
                Event::BackToLobby => self.back_to_lobby += 1,
                Event::SkinChanged { .. } => self.skins += 1,
                _ => {}
            }
        }

        if after.get_round_id() != before.get_round_id() && after.get_round_id() != 0 {
            self.rounds += 1;
        }
        for (id, player) in before.player_states.iter() {
            if let Some(later) = after.player_states.get(id) {
                if player.play == PlayState::Playing && later.play == PlayState::Out {
                    self.deaths += 1;
                }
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
