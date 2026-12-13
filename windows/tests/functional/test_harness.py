"""The harness itself: a long run completes, and runs don't depend on how many ticks run per frame (drawing doesn't
change state). Determinism is left to the simulation's FroggyRand discipline and the rollback harness."""

import unittest

import rt


class LongRun(unittest.TestCase):
    def test_completes(self):
        run = rt.run("long_run.rtt")
        self.assertEqual(run.data["last_tick"], 3000)
        # Several rounds with deaths of every kind it reaches.
        self.assertGreaterEqual(len(run.events("death")), 4)
        self.assertGreaterEqual(run.state_at(3000)["round"], 3)


class SameAtAnyTicksPerFrame(unittest.TestCase):
    def test_lobby(self):
        rt.assert_same("lobby_raft_start.rtt")

    def test_title(self):
        rt.assert_same("title_to_lobby.rtt")


if __name__ == "__main__":
    unittest.main()
