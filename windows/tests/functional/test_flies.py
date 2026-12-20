"""The flies minigame (docs/flies.md, core's flies.rs), entered with the console's flies command."""

import unittest

import rt

COUNTDOWN_TICKS = 3 * 60
GAME_TICKS = 45 * 60
END_TICKS = 4 * 60
FLY_COUNT = 3


class Flies(unittest.TestCase):
    def test_a_game_of_flies(self):
        run = rt.run("flies.rtt")

        # The countdown, the game, the results, then the lobby.
        states = [(e["tick"], e["state"]) for e in run.events("state")]
        self.assertEqual(states, [
            (1, "FliesWarmup"),
            (1 + COUNTDOWN_TICKS, "Flies"),
            (1 + COUNTDOWN_TICKS + GAME_TICKS + 1, "FliesEnd"),
            (1 + COUNTDOWN_TICKS + GAME_TICKS + 1 + END_TICKS + 1, "Lobby"),
        ])
        go = states[1][0]
        end = states[2][0]

        # Nobody moves in the countdown (p2 presses in it).
        for controller in (1, 2):
            self.assertEqual(run.player_at(1, controller)["pos"], run.player_at(go - 1, controller)["pos"])

        # Flies come, never more than FLY_COUNT.
        counts = [run.state_at(t)["flies"] for t in range(go, end)]
        self.assertEqual(max(counts), FLY_COUNT)

        # Each catch is a point for whoever made it.
        catches = run.events("fly")
        self.assertGreater(len(catches), 0)
        for controller in (1, 2):
            caught = len([e for e in catches if e["controller"] == controller])
            self.assertEqual(run.player_at(end - 1, controller)["score"], caught, controller)

        # Back in the lobby: on the line, scores gone.
        for controller in (1, 2):
            player = run.player_at(run.ticks, controller)
            self.assertEqual((player["score"], player["play"], player["pos"][1]), (0, "Playing", 11), player)


if __name__ == "__main__":
    unittest.main()
