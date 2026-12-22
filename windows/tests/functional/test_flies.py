"""The flies minigame (docs/flies.md, core's flies.rs), entered with the console's flies command."""

import unittest

import rt

COUNTDOWN_TICKS = 3 * 60
GAME_TICKS = 30 * 60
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

        # Flies come, never more than FLY_COUNT.
        counts = [run.state_at(t)["flies"] for t in range(go, end)]
        self.assertEqual(max(counts), FLY_COUNT)

        # p1 steps onto the loose prize in the middle; p2's tongue yanks p1 a tile off it; p2 goes round and steals
        # it with its tongue, from three tiles off, and comes out of it the holder: nobody takes it back.
        taken = run.events("prize")
        self.assertEqual([(e["controller"], e["from"], e["pos"]) for e in taken], [
            (1, None, [9, 10]),
            (2, 1, [9, 10]),
        ])
        yanks = run.events("yank")
        self.assertEqual([(e["controller"], e["by"], e["from"], e["to"]) for e in yanks], [(1, 2, [9, 10], [9, 11])])
        self.assertLess(taken[0]["tick"], yanks[0]["tick"])
        self.assertEqual(run.player_at(taken[1]["tick"], 2)["pos"], [12, 10])

        # Each fly eaten is a tile more tongue (the score).
        for controller in (1, 2):
            eaten = len(run.events("fly", controller=controller))
            self.assertEqual(run.player_at(end - 1, controller)["score"], eaten, controller)

        # Back in the lobby: on the line, scores gone.
        for controller in (1, 2):
            player = run.player_at(run.ticks, controller)
            self.assertEqual((player["score"], player["play"], player["pos"][1]), (0, "Playing", 11), player)

    def test_deterministic(self):
        rt.assert_deterministic("flies.rtt")


if __name__ == "__main__":
    unittest.main()
