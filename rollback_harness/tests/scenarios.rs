// The harness's scenarios as tests: every one must pass (every peer confirms the reference run's inputs and
// states, nothing desyncs, everyone makes progress). Add a scenario for anything worth checking again, and keep
// failing soak runs here once fixed.

use rollback_harness::{run, Report, Scenario};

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

// Frozen for longer than the disconnect timeout: the others carry on without it, and it finds itself out.
#[test]
fn a_long_freeze_gets_a_machine_removed() {
    let report = assert_passes("name = long_freeze\n peers = 3\n freeze = 2 5000 4500\n seconds = 25");
    assert!(report.peers[2].removed, "\n{}", report.format());
    assert_eq!(report.leaves, 1);
}

// Soak run 48: a random player hopped onto the lobby river after a game ended (no raft outside the lobby), which
// asserted in core. See the @FIXME in core/src/map/river.rs.
#[test]
fn hopping_onto_the_lobby_river_after_a_game() {
    assert_passes("name = soak_48\n map_seed = 409636422\n net_seed = 49\n delay_ms = 57\n jitter_ms = 57\n loss = 0.0802\n duplicate = 0.0318\n drift_ppm = 448\n start_spread_ms = 37\n max_prediction = 9\n input_delay = 2\n press_rate = 0.0615\n min_progress = 0.2");
}
