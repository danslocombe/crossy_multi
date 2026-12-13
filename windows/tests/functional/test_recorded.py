"""Recorded games (--record): real play, replayed exactly.

These pin exact ticks: a recording replays the game as it was played, so any change in timing or outcome
is worth a look. If gameplay changes on purpose, re-record.
"""

import unittest

import rt


class Recorded3To0(unittest.TestCase):
    def test_p1_wins_three_nil(self):
        run = rt.run("recorded_3_0.rtt")

        self.assertEqual([(e["controller"], e["tick"]) for e in run.events("join")], [(1, 91), (2, 131)])
        self.assertEqual(run.first("state", state="RoundWarmup", round=1)["tick"], 565)

        deaths = run.events("death")
        self.assertEqual([(e["controller"], e["cause"], e["tick"]) for e in deaths],
                         [(2, "road", 1404), (2, "river", 2338), (2, "road", 2937)])

        self.assertEqual([(e["controller"], e["wins"], e["tick"]) for e in run.events("round_won")],
                         [(1, 1, 1645), (1, 2, 2579), (1, 3, 3178)])

        won = run.first("game_won")
        self.assertEqual((won["controller"], won["tick"]), (1, 3178))
        self.assertEqual(run.first("state", state="Lobby", round=0)["tick"], 1)
        self.assertEqual(run.last("state")["state"], "Lobby")

        # Lots of jostling on the way.
        self.assertGreaterEqual(len(run.events("push")), 20)


if __name__ == "__main__":
    unittest.main()
