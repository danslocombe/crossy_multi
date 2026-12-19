"""Rounds: dying to cars, rivers and the screen, pushing, and winning rounds and the game."""

import unittest

import rt


def death_during_hop(test, run, controller):
    """The controller's first death happens during the hop before it (hops take 8 ticks). Returns the
    death and the hop."""
    death = run.first("death", controller=controller)
    test.assertIsNotNone(death)
    hops_before = [h for h in run.events("hop", controller=controller) if h["tick"] <= death["tick"]]
    hop = hops_before[-1]
    test.assertGreaterEqual(death["tick"], hop["tick"])
    test.assertLessEqual(death["tick"], hop["tick"] + 9)
    return death, hop


class CarDeath(unittest.TestCase):
    def test_run_over_on_the_road(self):
        run = rt.run("car_death.rtt")
        self.assertEqual(run.rows(1)[4], "Road")
        # The round's crowd is there from the start, though start_round fast-forwards to it (it used to be made only
        # when the client saw the countdown start).
        self.assertGreater(run.state_at(1)["spectators"], 0)

        death, hop = death_during_hop(self, run, 1)
        self.assertEqual(death["cause"], "road")
        # Hit by a car on (9,3) while hopping there from (9,4): mid-hop, cars are checked at the target.
        self.assertEqual(hop["to"], [9, 3])
        self.assertEqual(death["pos"], [9, 4])
        self.assertEqual(death["moving_to"], [9, 3])
        self.assertIsNone(run.first("death", controller=2))

        # Being run over leaves a corpse, and the toad isn't drawn.
        self.assertEqual(run.state_at(death["tick"])["corpses"], 1)
        self.assertFalse(run.player_at(death["tick"], 1)["drawn"])

        # The death ends the round; p2 wins it and round 2 starts.
        self.assertEqual(run.first("state", state="RoundCooldown")["tick"], death["tick"])
        won = run.first("round_won")
        self.assertEqual((won["controller"], won["wins"]), (2, 1))
        warmup = run.first("state", state="RoundWarmup", round=2)
        self.assertEqual(warmup["tick"], won["tick"])
        self.assertEqual(run.first("state", state="Round", round=2)["tick"], warmup["tick"] + 181)

        # Everyone is back in the game for round 2, and drawn.
        for controller in (1, 2):
            self.assertEqual(run.player_at(600, controller)["play"], "Playing")
            self.assertTrue(run.player_at(600, controller)["drawn"])


class RiverDrown(unittest.TestCase):
    def test_drown_in_the_river(self):
        run = rt.run("river_drown.rtt")
        self.assertEqual(run.rows(1)[11], "River")

        death, hop = death_during_hop(self, run, 1)
        self.assertEqual(death["cause"], "river")
        # Drowned on landing in the water.
        self.assertEqual(hop["to"], [9, 11])
        self.assertEqual(death["pos"], [9, 11])

        # Drowning leaves no corpse.
        self.assertEqual(run.state_at(death["tick"] + 30)["corpses"], 0)
        self.assertEqual(run.first("round_won")["controller"], 2)


class Push(unittest.TestCase):
    def test_hopping_into_a_player_pushes_them(self):
        run = rt.run("push.rtt")
        self.assertEqual(run.player_at(29, 1)["pos"], [9, 16])
        self.assertEqual(run.player_at(29, 2)["pos"], [10, 16])

        # p1 presses right on tick 30 into p2, who is pushed the same way on the same tick.
        push = run.first("push")
        self.assertEqual((push["tick"], push["controller"], push["by"]), (30, 2, 1))
        # Being pushed isn't a hop of your own.
        self.assertIsNone(run.first("hop", controller=2))

        self.assertEqual(run.player_at(120, 1)["pos"], [10, 16])
        self.assertEqual(run.player_at(120, 2)["pos"], [11, 16])
        self.assertEqual(run.events("death"), [])


class ScreenKill(unittest.TestCase):
    def test_left_behind_falls_off_the_screen(self):
        run = rt.run("screen_kill.rtt")

        # The screen follows the leader, six rows behind them.
        self.assertEqual(run.state_at(1)["screen_y"], 0)
        death = run.first("death", controller=2)
        self.assertEqual(death["cause"], "screen")
        self.assertEqual(death["pos"], [10, 16])
        self.assertLess(run.state_at(death["tick"])["screen_y"], 16 - 24)

        # p1 got there by climbing and is still alive.
        self.assertIsNone(run.first("death", controller=1))
        self.assertLessEqual(run.player_at(death["tick"], 1)["pos"][1], -2)


class GameWinner(unittest.TestCase):
    def test_the_winner_can_walk_onto_the_lobby_river(self):
        # During the winner screen there's no raft, but the winner can walk onto the lobby river where it would be.
        # This used to crash the game (rt.run fails on a panic).
        run = rt.run("winner_raft.rtt")
        won = run.first("game_won")
        boarded = run.events("hop", controller=1)[-2]
        self.assertGreater(boarded["tick"], won["tick"])
        self.assertIsNone(boarded["to"])
        self.assertGreater(run.first("state", state="Lobby")["tick"], boarded["tick"])

    def test_three_round_wins_win_the_game(self):
        run = rt.run("game_winner.rtt")

        deaths = run.events("death", controller=2)
        self.assertEqual(len(deaths), 3)
        self.assertEqual(run.events("death", controller=1), [])

        wins = run.events("round_won", controller=1)
        self.assertEqual([w["wins"] for w in wins], [1, 2, 3])

        # The third win goes straight to the winner screen, then back to the lobby.
        won = run.first("game_won")
        self.assertEqual(won["controller"], 1)
        self.assertEqual(wins[2]["tick"], won["tick"])
        self.assertEqual(run.first("state", state="EndWinner")["tick"], won["tick"])
        lobby = run.first("state", state="Lobby")
        self.assertIsNotNone(lobby)
        self.assertGreater(lobby["tick"], won["tick"])

        # The winner's crowns (their wins so far) show at the start of round 3.
        round3 = run.first("state", state="RoundWarmup", round=3)["tick"]
        crowns = [run.state_at(t)["crowns"] for t in range(round3, round3 + 60)]
        self.assertEqual(max(crowns), 2)


if __name__ == "__main__":
    unittest.main()
