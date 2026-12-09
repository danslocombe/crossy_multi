"""Networked games (--net, windows/src/net_game.rs): two game processes on this machine, bots in both, talking over
UDP on localhost. Real time, so about 15 seconds. See docs/rollback.md."""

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
        args = [rt.binary(), "--net", str(peer), "--net-peers", peers, "--net-bot",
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


class NetGame(unittest.TestCase):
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
