"""The harness itself: runs are deterministic and don't depend on how many ticks run per frame."""

import unittest

import rt


class LongRun(unittest.TestCase):
    def test_completes(self):
        run = rt.run("long_run.rtt")
        self.assertEqual(run.data["last_tick"], 3000)
        # Several rounds with deaths of every kind it reaches.
        self.assertGreaterEqual(len(run.events("death")), 4)
        self.assertGreaterEqual(run.state_at(3000)["round"], 3)

    def test_deterministic(self):
        rt.assert_deterministic("long_run.rtt")

    def test_same_at_any_ticks_per_frame(self):
        rt.assert_same("long_run.rtt")


class SameAtAnyTicksPerFrame(unittest.TestCase):
    def test_lobby(self):
        rt.assert_same("lobby_raft_start.rtt")

    def test_title(self):
        rt.assert_same("title_to_lobby.rtt")


if __name__ == "__main__":
    unittest.main()
