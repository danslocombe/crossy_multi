"""Networked games (windows/src/net_game.rs). See docs/rollback.md.

NetLoopback: the net_loopback scene (start net): this window's session against a bot's session in the same process,
linked by queues through the fake lag (net_loopback.rs). Test mode like any other test: hidden, 16 ticks a frame,
deterministic, so the numbers it checks are the same every run. Peer 0 starts the session and the others join it
(hello, welcome), as in a real game: the bot joins this window's session, or (--net 1) this window joins the bot's.

NetWindows: two game processes on this machine, bots in both, talking over UDP on localhost, in real time with their
windows showing (about 35 seconds). Only with RT_NET=1: they cover the socket, which the loopback doesn't."""

import os
import re
import subprocess
import time
import unittest

import rt

STATUS = re.compile(r"net: peer (\d+) frame (\d+) confirmed (\d+) \| rtt p\d+ (\d+)ms \| rollbacks (\d+)")


def run_pair(name, ticks, first_args, ports=(7130, 7131)):
    """Both windows for `ticks` ticks (windowed, captures at the end), the second started a second after the first;
    first_args go to the first only (fake lag applies to both directions of the window it's set in). Returns their
    console output."""
    out_dir = os.path.join(rt.OUT_ROOT, name)
    os.makedirs(out_dir, exist_ok=True)
    peers = "127.0.0.1:%d,127.0.0.1:%d" % ports
    processes = []
    for peer in range(2):
        capture_dir = os.path.join(out_dir, "p%d" % peer)
        os.makedirs(capture_dir, exist_ok=True)
        args = [rt.binary(), "--net", str(peer), "--net-peers", peers, "--net-bot", "--net-round",
                "--screenshot", str(ticks), "--screenshot-dir", capture_dir]
        if peer == 0:
            args += first_args
        log = open(os.path.join(out_dir, "p%d.txt" % peer), "w")
        processes.append((subprocess.Popen(args, stdout=log, stderr=subprocess.STDOUT, cwd=rt.REPO), log))
        if peer == 0:
            time.sleep(1)

    outputs = []
    for peer, (process, log) in enumerate(processes):
        try:
            process.wait(timeout=120)
        finally:
            log.close()
        with open(os.path.join(out_dir, "p%d.txt" % peer)) as f:
            outputs.append(f.read())
    return outputs


def last_status(output):
    matches = STATUS.findall(output)
    if not matches:
        return None
    peer, frame, confirmed, rtt, rollbacks = (int(x) for x in matches[-1])
    return {"frame": frame, "confirmed": confirmed, "rtt": rtt, "rollbacks": rollbacks}


LAGGY = ["--net-delay-ms", "60", "--net-jitter-ms", "20", "--net-loss", "0.03"]


class NetLoopback(unittest.TestCase):
    def check_session(self, run):
        net = run.data["net"]
        self.assertTrue(net["connected"], net)
        self.assertEqual(net["desyncs"], 0, net)
        self.assertFalse(net["removed"], net)
        self.assertTrue(net["joined"], net)
        # Close behind: the session waits a few frames for a machine joining it.
        self.assertGreater(net["frame"], run.ticks - 30, net)
        # Two rounds, each ending with this window's player dying (its inputs go through the session).
        self.assertEqual(len(run.events("state", state="RoundCooldown")), 2)
        self.assertEqual(len(run.events("death", controller=1)), 2)
        self.assertGreater(len(run.events("hop", controller=1)), 20)
        return net

    def test_plays_against_a_bot(self):
        net = self.check_session(rt.run("net_loopback.rtt"))
        # Peer 1 updates straight after this one, so everything's confirmed within a frame.
        self.assertGreaterEqual(net["confirmed"], net["frame"] - 1, net)
        self.assertEqual(net["stalled"], 0, net)

    def test_going_to_a_new_lobby_is_refused(self):
        # The audit's fourth: going to a new lobby (pause menu, console) restarted the local game under the session,
        # so the window drew another seed's map than the one it was simulating. A networked game's menu has no Lobby,
        # and the console's lobby is refused: the run is the plain one, the same map.
        plain = rt.run("net_loopback.rtt")
        run = rt.run("net_loopback.rtt", extra_args=["-c", "lobby"], tag="lobby")
        self.check_session(run)
        self.assertEqual(run.data["map"], plain.data["map"])

    def test_two_players_in_one_window(self):
        # Players join by pressing, as many as a window has devices: here two, as peer 0's first two slots.
        run = rt.run("net_two_local.rtt")
        net = run.data["net"]
        self.assertTrue(net["connected"], net)
        self.assertEqual(net["desyncs"], 0, net)
        self.assertEqual([(e["controller"], e["player_id"]) for e in run.events("join")], [(1, 0), (2, 1)])
        for controller in (1, 2):
            self.assertGreater(len(run.events("hop", controller=controller)), 20)
            self.assertEqual(len(run.events("death", controller=controller)), 1)
        self.assertEqual(len(run.events("state", state="RoundCooldown")), 1)

    def test_slow_lossy_link(self):
        net = self.check_session(rt.run("net_loopback.rtt", extra_args=LAGGY, tag="laggy"))
        # 60ms each way plus up to 20ms jitter, as the session measures it.
        self.assertGreater(net["rtt_ms"], 110, net)
        self.assertLess(net["rtt_ms"], 170, net)
        self.assertGreater(net["rollbacks"], 0, net)
        self.assertGreater(net["max_rollback"], 1, net)
        # Losing messages doesn't stop the game: confirmed close behind.
        self.assertGreater(net["confirmed"], net["frame"] - 30, net)
        self.assertLess(net["stalled"], 30, net)

    def test_joins_a_session_under_way(self):
        # This window is peer 1: the bot's peer 0 starts the session and this window joins it (hello, welcome with
        # the state, catching up). Nothing gets through for its first 6 seconds, so the welcome comes with the game
        # 6 seconds in; its player's press at tick 20, before the welcome, joins once it's in.
        run = rt.run("net_loopback.rtt", extra_args=["--net", "1", "-c", "net_outage 6"], tag="joiner")
        net = run.data["net"]
        self.assertTrue(net["joined"], net)
        self.assertEqual(net["desyncs"], 0, net)
        self.assertFalse(net["removed"], net)
        self.assertEqual(net["peers_removed"], [False, False, False, False], net)
        self.assertGreater(net["frame"], run.ticks - 30, net)
        with open(os.path.join(run.out_dir, "output.txt"), encoding="utf-8") as f:
            self.assertIn("net: joined the session at frame 361", f.read())
        joins = run.events("join")
        self.assertEqual([(j["controller"], j["player_id"]) for j in joins], [(1, 8)])
        self.assertLess(joins[0]["tick"], 6 * 60 + 60, joins)
        self.assertGreater(len(run.events("hop", controller=1)), 20)
        self.assertEqual(len(run.events("state", state="RoundCooldown")), 1)

    def test_a_machine_that_stops_is_removed_after_5_seconds(self):
        # Three peers: this window and two bots; one bot's machine stops dead 8 seconds in. Everyone waits for it for
        # the disconnect timeout (5s: SessionConfig), then it's removed and the game goes on without it.
        peers = "127.0.0.1:7140,127.0.0.1:7141,127.0.0.1:7142"
        run = rt.run("net_loopback.rtt", extra_args=["--net-peers", peers, "-c", "net_stop 2 8"], tag="stop")
        net = run.data["net"]
        self.assertEqual(net["desyncs"], 0, net)
        self.assertFalse(net["removed"], net)
        self.assertEqual(net["peers_removed"], [False, False, True, False], net)
        # Stalled about the 5s (300 ticks) it took to give up on it, and no longer.
        self.assertGreater(net["stalled"], 250, net)
        self.assertLess(net["stalled"], 360, net)
        # Then played on: this window's player still hopping at the end.
        self.assertGreater(net["frame"], run.ticks - 400, net)
        last_hop = run.last("hop", controller=1)
        self.assertGreater(last_hop["tick"], 8 * 60 + 360, last_hop)
        # The screen says so: waiting while it's held up (from half a second in), then that a peer's gone, then nothing.
        self.assertIsNone(run.state_at(8 * 60 - 1)["net_message"])
        self.assertEqual(run.state_at(8 * 60 + 60)["net_message"], "waiting")
        removed = None
        for state in run.data["states"]:
            if state["tick"] > 8 * 60 and state["net_message"] == "disconnected":
                removed = state["tick"]
                break
        self.assertIsNotNone(removed)
        self.assertLess(removed, 8 * 60 + 360)
        self.assertEqual(run.state_at(removed + 170)["net_message"], "disconnected")
        self.assertIsNone(run.state_at(removed + 200)["net_message"])
        # Leaving isn't dying: the stopped machine's player goes without a corpse (the client used to play a death
        # for anyone gone from the game). Nobody dies between the stop and a second after the removal.
        for state in run.data["states"]:
            if 8 * 60 <= state["tick"] <= 8 * 60 + 360 + 60:
                self.assertEqual(state["corpses"], 0, state["tick"])

    def test_the_other_machine_going_sends_a_two_player_game_back_to_the_lobby(self):
        # Two machines, one player each: the bot's machine stops dead 8 seconds in (in the countdown). Once it's removed
        # (the 5s timeout) there aren't enough players to go on, so the game goes back to the lobby at once (through
        # the all-left screen; it used to run the countdown on to "go" first), and this window plays on there.
        run = rt.run("net_loopback.rtt", extra_args=["-c", "net_stop 1 8"], tag="stop_two")
        self.assertEqual(run.data["net"]["peers_removed"], [False, True, False, False], run.data["net"])
        after_stop = [e for e in run.events("state") if e["tick"] > 8 * 60]
        self.assertEqual([e["state"] for e in after_stop], ["EndAllLeft", "Lobby"], after_stop)
        self.assertLess(after_stop[0]["tick"], 8 * 60 + 360, after_stop)
        self.assertGreater(run.last("hop", controller=1)["tick"], after_stop[1]["tick"])
        # The round's crowd went with it: the all-left screen is the lobby (it used to keep the crowd on it).
        self.assertGreater(run.state_at(after_stop[0]["tick"] - 1)["spectators"], 0)
        for tick in range(after_stop[0]["tick"], after_stop[1]["tick"] + 1):
            self.assertEqual(run.state_at(tick)["spectators"], 0, tick)

    def test_losing_the_coordinator_falls_back_to_a_local_lobby(self):
        # This window is peer 1; the coordinator's machine (peer 0, a bot) stops dead 8 seconds in. There's no host
        # migration: after the timeout the session's over for this window, which goes back to a local game in the
        # lobby. Its player joins again with their next press and plays on.
        run = rt.run("net_loopback.rtt", extra_args=["--net", "1", "-c", "net_stop 0 8"], tag="lost_coordinator")
        after_stop = [e for e in run.events("state") if e["tick"] > 8 * 60]
        self.assertEqual([e["state"] for e in after_stop], ["Lobby"], after_stop)
        fell_back = after_stop[0]["tick"]
        self.assertLess(fell_back, 8 * 60 + 360)
        self.assertEqual(run.first("leave", controller=1)["tick"], fell_back)
        rejoined = [e for e in run.events("join", controller=1) if e["tick"] > fell_back]
        self.assertEqual(len(rejoined), 1, run.events("join"))
        self.assertGreater(run.last("hop", controller=1)["tick"], rejoined[0]["tick"])
        self.assertEqual(run.data["states"][-1]["state"], "Lobby")

@unittest.skipUnless(os.environ.get("RT_NET") == "1", "two real windows over UDP: set RT_NET=1")
class NetWindows(unittest.TestCase):
    def check_pair(self, outputs, ticks):
        for peer, output in enumerate(outputs):
            other = 1 - peer
            self.assertIn("net: connected to peer %d" % other, output, "peer %d never heard from peer %d" % (peer, other))
            self.assertNotIn("DESYNC", output)
            self.assertNotIn("panicked", output)
            status = last_status(output)
            self.assertIsNotNone(status, "peer %d printed no status" % peer)
            # Most of the run played (the first window waits a second for the second).
            self.assertGreater(status["confirmed"], ticks * 0.6, status)
        return [last_status(output) for output in outputs]

    def test_two_windows_play_together(self):
        ticks = 600
        self.check_pair(run_pair("net_pair", ticks, []), ticks)

    def test_two_windows_on_a_slow_lossy_link(self):
        ticks = 900
        statuses = self.check_pair(run_pair("net_pair_slow", ticks, ["--net-delay-ms", "60", "--net-jitter-ms", "20", "--net-loss", "0.03"]), ticks)
        for status in statuses:
            # About 120ms there and back plus jitter (both ways set in the first window), measured by the sessions.
            self.assertGreater(status["rtt"], 90, status)
            self.assertLess(status["rtt"], 250, status)
            self.assertGreater(status["rollbacks"], 0, status)


if __name__ == "__main__":
    unittest.main()
