"""Title screen and lobby: joining, drowning, and starting a game from the raft."""

import unittest

import rt


class TitleToLobby(unittest.TestCase):
    def test_action_leaves_the_title(self):
        run = rt.run("title_to_lobby.rtt")
        # p1 presses action on tick 30; the title fades out over 110 ticks.
        self.assertTrue(run.state_at(29)["title"])
        self.assertTrue(run.state_at(30)["title"])
        self.assertEqual(run.first("title_left")["tick"], 140)
        self.assertFalse(run.state_at(200)["title"])
        self.assertEqual(run.state_at(200)["state"], "Lobby")
        # Leaving the title doesn't join anyone.
        self.assertEqual(run.events("join"), [])


class LobbyJoin(unittest.TestCase):
    def test_each_controller_joins_with_its_first_press(self):
        run = rt.run("lobby_join.rtt")
        joins = run.events("join")
        self.assertEqual([(e["controller"], e["tick"], e["player_id"]) for e in joins],
                         [(1, 10, 0), (2, 40, 1), (3, 70, 2)])

        # The joining press also moves the player (right).
        for controller, tick in ((1, 10), (2, 40), (3, 70)):
            hop = run.first("hop", controller=controller)
            self.assertEqual(hop["tick"], tick)
            self.assertEqual(hop["to"][0], hop["from"][0] + 1)
            self.assertEqual(hop["to"][1], hop["from"][1])

        self.assertEqual(len(run.state_at(120)["players"]), 3)
        self.assertEqual(run.events("leave"), [])


class LobbyDrown(unittest.TestCase):
    def test_hopping_into_the_river_removes_the_player(self):
        run = rt.run("lobby_drown.rtt")
        self.assertEqual(run.rows(0)[14], "LobbyRiver")

        last_hop = run.last("hop", controller=1)
        self.assertEqual(last_hop["to"], [12, 14])

        leave = run.first("leave", controller=1)
        self.assertIsNotNone(leave)
        # Removed as the hop into the river lands (hops take 8 ticks).
        self.assertGreater(leave["tick"], last_hop["tick"])
        self.assertLessEqual(leave["tick"], last_hop["tick"] + 10)
        self.assertEqual(run.state_at(120)["players"], [])
        # Drowned in the lobby: a death in the river, and removed from the game the same tick.
        deaths = run.events("death")
        self.assertEqual([(d["controller"], d["cause"], d["tick"]) for d in deaths], [(1, "river", leave["tick"])])


class LobbyRaftStart(unittest.TestCase):
    def test_everyone_on_the_raft_starts_the_game(self):
        run = rt.run("lobby_raft_start.rtt")

        # Both players end up on the raft (a log in the lobby river).
        for controller in (1, 2):
            self.assertIsNone(run.last("hop", controller=controller)["to"])

        boarded = max(run.last("hop", controller=1)["tick"], run.last("hop", controller=2)["tick"])
        warmup = run.first("state", state="RoundWarmup")
        self.assertIsNotNone(warmup)
        self.assertEqual(warmup["round"], 1)
        # The raft waits for everyone, then sails off before the countdown starts.
        self.assertGreater(warmup["tick"], boarded + 40)
        self.assertLess(warmup["tick"], boarded + 600)

        self.assertEqual(run.first("state", state="Round")["round"], 1)
        self.assertEqual(run.events("leave"), [])

    def test_joining_during_the_countdown_sits_out_the_round(self):
        # The audit's third bug: a player joining during the countdown used to be put in the round at "go", ahead of
        # the start line. They wait for the next lineup (core's test puts them on the line then), hidden.
        run = rt.run("countdown_join.rtt")
        joined = run.first("join", controller=3)
        self.assertEqual(run.state_at(joined["tick"])["state"], "RoundWarmup")
        go = run.first("state", state="Round")
        self.assertGreater(go["tick"], joined["tick"])

        for tick in (go["tick"], run.ticks):
            for controller in (1, 2):
                player = run.player_at(tick, controller)
                self.assertEqual((player["play"], player["drawn"], player["pos"][1]), ("Playing", True, 16), (tick, player))
            joiner = run.player_at(tick, 3)
            self.assertEqual((joiner["play"], joiner["drawn"]), ("Waiting", False), (tick, joiner))



class OutfitSwitch(unittest.TestCase):
    def test_standing_on_an_outfit_switcher_takes_its_skin(self):
        # Switchers are game state (core): they appear now and then in the lobby; p1 walks onto one.
        run = rt.run("outfit_switch.rtt")
        landed = run.last("hop", controller=1)
        self.assertEqual(landed["to"], [10, 8])
        switch = run.first("skin", controller=1)
        self.assertEqual(switch["skin"], "Wosh")
        self.assertGreater(switch["tick"], landed["tick"])
        self.assertLessEqual(switch["tick"], landed["tick"] + 9)
        self.assertEqual(run.state_at(run.ticks)["players"][0]["skin"], "Wosh")


if __name__ == "__main__":
    unittest.main()
