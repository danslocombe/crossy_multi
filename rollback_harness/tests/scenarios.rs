// The harness's scenarios as tests: every one must pass (every peer confirms the reference run's inputs and
// states, nothing desyncs, everyone makes progress). Add a scenario for anything worth checking again, and keep
// failing soak runs here once fixed.

use rollback_harness::{run, Phase, Report, Scenario};

fn scenario(lines : &str) -> Scenario {
    let mut scenario = Scenario::default();
    scenario.seconds = 20;
    if let Err(e) = scenario.parse_into(lines) {
        panic!("bad scenario: {}", e);
    }
    scenario
}

fn assert_passes(lines : &str) -> Report {
    let report = run(&scenario(lines));
    assert!(report.passed(), "\n{}", report.format());
    // Most of the run was checked (confirmation trails the newest frame by about the delay).
    assert!(report.checked_frames as f64 > 0.5 * report.peers[0].updates as f64, "\n{}", report.format());
    report
}

#[test]
fn lan() {
    let report = assert_passes("name = lan\n delay_ms = 3\n jitter_ms = 2\n loss = 0");
    assert_eq!(report.peers[0].stats.stalled, 0);
}

#[test]
fn internet() {
    let report = assert_passes("name = internet");
    assert!(report.peers[0].stats.rollbacks > 0);
}

#[test]
fn bad_connection_stalls_but_agrees() {
    let report = assert_passes("name = bad\n delay_ms = 150\n jitter_ms = 50\n loss = 0.1\n min_progress = 0.3");
    assert!(report.peers[0].stats.stalled > 0);
}

// Four machines with two players each, pressing at random: lots of pushes and deaths to get wrong.
#[test]
fn crowd_of_four_peers() {
    let report = assert_passes("name = crowd\n peers = 4\n players_per_peer = 2\n inputs = random\n press_rate = 0.15\n delay_ms = 60\n jitter_ms = 20");
    assert!(report.pushes > 10, "\n{}", report.format());
    assert!(report.deaths > 5, "\n{}", report.format());
}

#[test]
fn bots_only() {
    assert_passes("name = bots\n peers = 3\n inputs = bots\n delay_ms = 30");
}

#[test]
fn input_delay() {
    let report = assert_passes("name = input_delay\n input_delay = 2\n delay_ms = 30\n jitter_ms = 4\n loss = 0");
    // Two frames of delay cover two frames of the one-way trip.
    assert!(report.peers[0].stats.max_rollback <= 1, "\n{}", report.format());
}

#[test]
fn clock_drift_with_time_sync() {
    let report = assert_passes("name = drift\n seconds = 60\n drift_ppm = 3000");
    // The fast peer waits now and then.
    assert!(report.peers[0].stats.waited > 0, "\n{}", report.format());
}

#[test]
fn clock_drift_without_time_sync() {
    assert_passes("name = drift_nosync\n seconds = 60\n drift_ppm = 3000\n time_sync = false");
}

#[test]
fn staggered_start() {
    assert_passes("name = spread\n peers = 3\n start_spread_ms = 700");
}

#[test]
fn frozen_peer() {
    let report = assert_passes("name = freeze\n freeze = 1 8000 1500");
    assert!(report.peers[1].missed > 0);
    assert!(report.peers[0].longest_stall > 60, "\n{}", report.format());
}

#[test]
fn outage() {
    let report = assert_passes("name = outage\n outage = 8000 2000");
    assert!(report.net.lost > 100);
}

#[test]
fn everything_at_once() {
    assert_passes("name = everything\n peers = 3\n players_per_peer = 2\n delay_ms = 80\n jitter_ms = 40\n loss = 0.08\n duplicate = 0.05\n drift_ppm = 2000\n start_spread_ms = 300\n freeze = 2 5000 700\n outage = 12000 1000\n min_progress = 0.3");
}

// The same scenario plays out exactly the same.
#[test]
fn runs_are_deterministic() {
    let a = run(&scenario("name = determinism\n peers = 3\n jitter_ms = 30\n loss = 0.05")).format();
    let b = run(&scenario("name = determinism\n peers = 3\n jitter_ms = 30\n loss = 0.05")).format();
    assert_eq!(a, b);
}

#[test]
fn scenario_text_round_trips() {
    let original = scenario("name = text\n peers = 3\n freeze = 1 100 200\n outage = 5 6\n cut = 2 0 7 8\n join = 2 300\n leave = 1 900\n disconnect_timeout_ms = 1500\n inputs = bots\n loss = 0.125");
    let mut read = Scenario::default();
    read.parse_into(&original.to_text()).unwrap();
    assert_eq!(read, original);
}

// Lifecycle: machines joining part way through and stopping dead.

#[test]
fn a_machine_joins() {
    let report = assert_passes("name = join\n peers = 3\n join = 2 6000");
    assert!(report.peers[2].joined);
    // Each machine's player, the two there from the start too: players join by asking.
    assert_eq!(report.joins, 3);
}

#[test]
fn a_machine_leaves() {
    let report = assert_passes("name = leave\n peers = 3\n leave = 2 4000");
    assert_eq!(report.leaves, 1);
}

#[test]
fn machines_come_and_go_while_pushing() {
    let report = assert_passes("name = come_and_go\n peers = 4\n players_per_peer = 2\n inputs = random\n press_rate = 0.15\n seconds = 40\n delay_ms = 60\n jitter_ms = 20\n loss = 0.05\n join = 2 5000\n join = 3 9000\n leave = 1 14000\n leave = 3 22000\n min_progress = 0.3");
    assert_eq!(report.joins, 8);
    assert_eq!(report.leaves, 4);
    assert!(report.pushes > 5, "\n{}", report.format());
}

#[test]
fn a_joiner_on_a_bad_connection() {
    assert_passes("name = bad_join\n peers = 3\n seconds = 30\n join = 2 5000\n delay_ms = 140\n jitter_ms = 50\n loss = 0.1\n min_progress = 0.2");
}

// The machine stops just after the link from it to another peer went down: the coordinator mustn't remove it
// from a frame that peer doesn't have (the others may have confirmed later ones).
#[test]
fn a_machine_leaves_during_a_partition() {
    assert_passes("name = partition_leave\n peers = 4\n inputs = random\n press_rate = 0.2\n cut = 3 1 9000 2000\n leave = 3 10500\n seconds = 25\n delay_ms = 30\n jitter_ms = 5\n loss = 0");
}

// Frozen for longer than the disconnect timeout (the game's: 5 seconds): the others carry on without it, and it finds
// itself out.
#[test]
fn a_long_freeze_gets_a_machine_removed() {
    let report = assert_passes("name = long_freeze\n peers = 3\n freeze = 2 5000 6000\n seconds = 25");
    assert!(report.peers[2].removed, "\n{}", report.format());
    assert_eq!(report.leaves, 1);
}

// Frozen for a bit under the timeout (a 4 second hitch: loading, a window dragged): everyone waits, nobody's removed.
#[test]
fn a_hitch_under_the_timeout_is_waited_for() {
    let report = assert_passes("name = hitch\n peers = 3\n freeze = 2 5000 4000\n seconds = 25\n delay_ms = 40\n jitter_ms = 10");
    assert!(!report.peers[2].removed, "\n{}", report.format());
    assert_eq!(report.leaves, 0);
    assert!(report.peers[0].longest_stall > 200, "\n{}", report.format());
}

// As the game runs (NetGame): peer 0 starts the session and every other machine joins it, asking for its players
// before its welcome comes (the NetPeer holds the joins).
#[test]
fn everyone_but_the_coordinator_joins() {
    let report = assert_passes("name = all_join\n peers = 4\n players_per_peer = 2\n inputs = random\n join = 1 0\n join = 2 300\n join = 3 2000\n delay_ms = 60\n jitter_ms = 20");
    assert_eq!(report.joins, 8, "\n{}", report.format());
    for p in 1..4 {
        assert!(report.peers[p].joined, "\n{}", report.format());
    }
}

#[test]
fn everyone_but_the_coordinator_joins_the_lobby() {
    let report = assert_passes(&lobby_scenario("name = all_join_lobby\n seconds = 90\n peers = 3\n inputs = random\n join = 1 0\n join = 2 0\n delay_ms = 80\n jitter_ms = 20"));
    assert_eq!(report.joins_in[Phase::Lobby.index()], 3, "\n{}", report.format());
    assert!(report.games >= 1, "\n{}", report.format());
}

// Soak run 48: a random player hopped onto the lobby river after a game ended (no raft outside the lobby), which
// asserted in core. See the @FIXME in core/src/map/river.rs.
#[test]
fn hopping_onto_the_lobby_river_after_a_game() {
    assert_passes("name = soak_48\n map_seed = 409636422\n net_seed = 49\n delay_ms = 57\n jitter_ms = 57\n loss = 0.0802\n duplicate = 0.0318\n drift_ppm = 448\n start_spread_ms = 37\n max_prediction = 9\n input_delay = 2\n press_rate = 0.0615\n min_progress = 0.2");
}

// The lobby: players start there (lobby = true) and walk onto the raft to start a game; the end of a game (one win
// with wins = 1, to get there quickly) shows the winner screen, then it's back to the lobby. Players who drown in
// the lobby are out of the game, and ask to join again after rejoin_ms. Scenarios that need games to end have
// random players: bots survive rounds for minutes.

const LOBBY : &str = "lobby = true\n wins = 1\n rejoin_ms = 1500\n disconnect_timeout_ms = 1000\n";

fn lobby_scenario(lines : &str) -> String {
    format!("{}{}", LOBBY, lines)
}

#[test]
fn lobby_to_games_and_back() {
    let report = assert_passes(&lobby_scenario("name = lobby_games\n seconds = 90"));
    assert!(report.games >= 2, "\n{}", report.format());
    assert!(report.back_to_lobby >= 2, "\n{}", report.format());
}

// Eight players pushing each other about the lobby and into the river, joining again.
#[test]
fn a_crowded_lobby() {
    let report = assert_passes(&lobby_scenario("name = crowded_lobby\n seconds = 90\n peers = 4\n players_per_peer = 2\n inputs = random\n lobby_wander = 0.4\n rejoin_ms = 1000\n delay_ms = 60\n jitter_ms = 20"));
    assert!(report.drowned > 0, "\n{}", report.format());
    assert!(report.joins > 8, "\n{}", report.format());
    assert!(report.games >= 1, "\n{}", report.format());
    assert!(report.pushes > 10, "\n{}", report.format());
}

// Twelve players asking for a game of eight: the four over are turned away, and keep asking (getting in when someone
// drowns).
#[test]
fn more_players_than_the_game_takes() {
    let report = assert_passes(&lobby_scenario("name = over_full\n seconds = 60\n peers = 4\n players_per_peer = 3\n inputs = random\n lobby_wander = 0.3\n rejoin_ms = 1000"));
    assert!(report.refused > 0, "\n{}", report.format());
    assert!(report.joins >= 8, "\n{}", report.format());
}

// Soak (full, warmup): a full game, a machine leaving mid-round and another player taking the place. The leaver's
// wins stayed in the round's win counts, and the next round's start panicked adding the newcomer to them.
#[test]
fn a_full_game_with_a_player_leaving_and_another_joining() {
    assert_passes("name = full_warmup\n map_seed = 2621168047\n peers = 4\n players_per_peer = 3\n seconds = 90\n delay_ms = 96\n jitter_ms = 21\n loss = 0.0487\n duplicate = 0.0143\n join = 2 warmup 1563\n leave = 3 warmup 634\n disconnect_timeout_ms = 2346\n inputs = random\n press_rate = 0.1386\n lobby = true\n wins = 1\n lobby_wander = 0.0718\n raft_wander = 0.0011\n rejoin_ms = 951\n min_progress = 0.2");
}

#[test]
fn a_machine_joins_mid_lobby() {
    let report = assert_passes(&lobby_scenario("name = join_lobby\n seconds = 90\n peers = 3\n join = 2 1000"));
    assert_eq!(report.joins_in[Phase::Lobby.index()], 3, "\n{}", report.format());
    assert!(report.games >= 1, "\n{}", report.format());
}

#[test]
fn a_machine_leaves_mid_lobby() {
    let report = assert_passes(&lobby_scenario("name = leave_lobby\n seconds = 60\n peers = 3\n leave = 2 1000"));
    assert_eq!(report.leaves_in[Phase::Lobby.index()], 1, "\n{}", report.format());
    assert!(report.games >= 1, "\n{}", report.format());
}

// Joining and leaving the lobby a game has come back to (half a second after it's back). Long enough for a second
// game's round, which the bots can climb for a minute or more.
#[test]
fn a_machine_joins_the_lobby_after_a_game() {
    let report = assert_passes(&lobby_scenario("name = join_lobby_after\n seconds = 180\n peers = 3\n join = 2 lobby 500"));
    assert!(report.peers[2].joined, "\n{}", report.format());
    assert_eq!(report.joins_in[Phase::Lobby.index()], 3, "\n{}", report.format());
    assert!(report.games >= 2, "\n{}", report.format());
}

#[test]
fn a_machine_leaves_the_lobby_after_a_game() {
    let report = assert_passes(&lobby_scenario("name = leave_lobby_after\n seconds = 60\n peers = 3\n inputs = random\n leave = 2 lobby 500"));
    assert_eq!(report.leaves_in[Phase::Lobby.index()], 1, "\n{}", report.format());
    assert!(report.games >= 2, "\n{}", report.format());
}

// The winner screen: the winner walks about the lobby (onto the river too), everyone else waits. A machine joining
// then has its player join then; one leaving then has its players leave then.
#[test]
fn a_machine_joins_on_the_winner_screen() {
    let report = assert_passes(&lobby_scenario("name = join_winner\n seconds = 60\n peers = 3\n join = 2 winner 0"));
    assert_eq!(report.joins_in[Phase::Winner.index()], 1, "\n{}", report.format());
}

#[test]
fn a_machine_leaves_on_the_winner_screen() {
    let report = assert_passes(&lobby_scenario("name = leave_winner\n seconds = 60\n peers = 3\n inputs = random\n leave = 2 winner 0"));
    assert_eq!(report.leaves_in[Phase::Winner.index()], 1, "\n{}", report.format());
}

// Both on a slow, lossy link, with players pushing each other about. Random players often all die (no winner, so no
// winner screen): long enough for a round that someone wins.
#[test]
fn machines_come_and_go_on_the_winner_screen_on_a_bad_connection() {
    let report = assert_passes(&lobby_scenario("name = winner_bad\n seconds = 240\n peers = 4\n players_per_peer = 2\n inputs = random\n join = 2 winner 0\n leave = 3 winner 0\n delay_ms = 120\n jitter_ms = 40\n loss = 0.08\n min_progress = 0.3"));
    assert_eq!(report.joins_in[Phase::Winner.index()], 2, "\n{}", report.format());
    assert_eq!(report.leaves_in[Phase::Winner.index()], 2, "\n{}", report.format());
}

// Everyone but one leaves mid-round (the round can't go on: EndAllLeft), and a machine joins straight after: it's
// welcomed with a state on the lobby's map.
#[test]
fn everyone_else_leaves_mid_round_then_a_machine_joins() {
    let report = assert_passes(&lobby_scenario("name = all_left_join\n seconds = 60\n peers = 3\n leave = 1 round 1500\n join = 2 all_left 0"));
    assert_eq!(report.leaves_in[Phase::Round.index()], 1, "\n{}", report.format());
    assert_eq!(report.joins_in[Phase::AllLeft.index()], 1, "\n{}", report.format());
}

// Soak (all_left 4): as above, with a player left on a log when the round ended. Players stayed where they were in
// the round, and the joiner (whose map had only the lobby) read the log's round's rows, which it never generated.
#[test]
fn joining_when_the_last_player_was_left_on_a_log() {
    assert_passes("name = all_left_4\n map_seed = 171278046\n net_seed = 5\n peers = 3\n seconds = 90\n delay_ms = 22\n jitter_ms = 18\n loss = 0.0371\n join = 2 all_left 1529\n leave = 1 round 5240\n disconnect_timeout_ms = 2017\n press_rate = 0.1256\n lobby = true\n wins = 1\n rejoin_ms = 1555\n min_progress = 0.2");
}

// Soak (rejoin_old 11), with NetPeer's old join bookkeeping: a player who drowned asked to join again while the
// session was stalled (160ms each way), the join looked done at once (it waited for the frame of the slot's last
// join, long committed), so they were reported gone and their device freed, and then the join went in: a toad
// nobody drives. NetPeer now waits for the slot's join frame to change. Five of a hundred such soak runs.
#[test]
fn rejoining_while_the_session_is_stalled() {
    assert_passes("name = rejoin_stalled\n map_seed = 1196659292\n net_seed = 12\n peers = 4\n players_per_peer = 3\n seconds = 60\n delay_ms = 158\n jitter_ms = 58\n loss = 0.0205\n disconnect_timeout_ms = 2660\n inputs = random\n press_rate = 0.1521\n lobby = true\n wins = 1\n lobby_wander = 0.5674\n rejoin_ms = 1164\n min_progress = 0.15");
}

#[test]
fn lobby_scenario_text_round_trips() {
    let original = scenario(&lobby_scenario("name = text\n peers = 3\n join = 2 winner 250\n leave = 1 all_left 0\n lobby_wander = 0.25\n raft_wander = 0.001"));
    let mut read = Scenario::default();
    read.parse_into(&original.to_text()).unwrap();
    assert_eq!(read, original);
}
