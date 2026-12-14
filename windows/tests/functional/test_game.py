"""A whole game, start to finish: rounds, the winner screen, back to the lobby.

Played by a bot (bot_game.rtt) for now: the recording of real play this used to replay (recorded_3_0) no longer
works since players join through core (they appear somewhere else), and is to be re-recorded (docs/todo.md). The
recording's test is in git (windows/tests/functional/test_recorded.py before the players plan's step 2).
"""

import unittest

import rt


class BotGame(unittest.TestCase):
    def test_a_bot_wins_a_whole_game(self):
        run = rt.run("bot_game.rtt")

        # p1 stands still: the screen leaves them behind every round, and the bot wins all three.
        deaths = run.events("death", controller=1)
        self.assertEqual([d["cause"] for d in deaths], ["screen", "screen", "screen"])
        self.assertEqual([s["round"] for s in run.events("state", state="RoundCooldown")], [1, 2, 3])
        self.assertEqual(run.events("round_won", controller=1), [])

        # Then the winner screen, and back to the lobby.
        end = run.first("state", state="EndWinner")
        self.assertGreater(end["tick"], deaths[-1]["tick"])
        self.assertEqual(run.last("state")["state"], "Lobby")


if __name__ == "__main__":
    unittest.main()
