"""Pushable blocks: a player pushes a lobby block along and stops at its region's edge."""

import unittest

import rt


class LobbyBlocks(unittest.TestCase):
    def test_pushing_a_lobby_block_and_stopping_at_the_region_edge(self):
        run = rt.run("push_blocks")
        pushes = run.events("block_push")
        self.assertEqual([(p["tick"], p["by"], p["from"], p["to"]) for p in pushes],
                         [(131, 1, [4, 11], [3, 11]), (142, 1, [3, 11], [2, 11])])

        # The block slides to its target and stops there; the other lobby block stays where it started.
        after = run.state_at(180)
        self.assertEqual(after["blocks"][0]["pos"], [2, 11])
        self.assertIsNone(after["blocks"][0]["moving_to"])
        self.assertEqual(after["blocks"][1]["pos"], [5, 12])

        # Further presses into the region's left edge are blocked: no more hops or pushes, the player stays put.
        self.assertEqual(run.events("hop")[-1]["tick"], 142)
        self.assertEqual(run.state_at(400)["players"][0]["pos"], [3, 11])


if __name__ == "__main__":
    unittest.main()
