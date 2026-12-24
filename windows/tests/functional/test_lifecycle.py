"""What lives how long in the client (docs/client-lifetimes.md): scenes (a round, the lobby, the winner screen, flies)
and sessions (a local game, a networked one) starting, ending and replacing each other. Each starts clean, and right
from its first frame."""

import os
import unittest

import rt


def with_lines(scene, name, lines, ticks=None):
    """The scene with more lines (`at <tick> <command>`), written next to the test outputs. Returns its path."""
    with open(rt.resolve(scene), encoding="utf-8") as f:
        text = f.read()
    if ticks is not None:
        old = [line for line in text.splitlines() if line.startswith("ticks ")][0]
        text = text.replace(old, "ticks %d" % ticks)
    os.makedirs(rt.OUT_ROOT, exist_ok=True)
    path = os.path.join(rt.OUT_ROOT, name + ".rtt")
    with open(path, "w", encoding="utf-8") as f:
        f.write(text.rstrip() + "\n" + "\n".join(lines) + "\n")
    return path


def states(run):
    return [(e["state"], e["round"]) for e in run.events("state")]


class Lifecycle(unittest.TestCase):
    def check_drawn(self, run):
        """Whoever's playing is drawn, and nobody else, every tick: also the first of a new scene (they used to be
        missing for a frame at every change)."""
        for state in run.data["states"]:
            for player in state["players"]:
                self.assertEqual(player["drawn"], player["play"] == "Playing", (state["tick"], state["state"], player))

    def check_scenes_start_clean(self, run):
        """Nothing of the last scene is in the first tick of a new one: its corpses, crowns or flies, or (going
        somewhere without one) its crowd."""
        previous = None
        for state in run.data["states"]:
            # The countdown, the round and its cooldown are one scene.
            if previous is not None and state["round"] != previous["round"]:
                where = (state["tick"], state["state"])
                self.assertEqual(state["corpses"], 0, where)
                self.assertEqual(state["crowns"], 0, where)
                self.assertEqual(state["flies"], 0, where)
                if state["round"] == 0:
                    self.assertEqual(state["spectators"], 0, where)
            previous = state

    def check(self, run):
        self.check_drawn(run)
        self.check_scenes_start_clean(run)


class Scenes(Lifecycle):
    def test_a_whole_game_and_the_next(self):
        # Rounds, the winner screen, the lobby, then another game in the same session.
        path = with_lines("game_winner", "game_after_game", ["at 1600 start_round 2"])
        run = rt.run(path)
        self.assertEqual(states(run), [
            ("Round", 1), ("RoundCooldown", 1),
            ("RoundWarmup", 2), ("Round", 2), ("RoundCooldown", 2),
            ("RoundWarmup", 3), ("Round", 3), ("RoundCooldown", 3),
            ("EndWinner", 0), ("Lobby", 0),
            ("Round", 1),
        ])
        self.check(run)
        # There was something to clear: p2's corpse, and the winner's crowns.
        self.assertEqual(max(s["corpses"] for s in run.data["states"]), 1)
        self.assertEqual(max(s["crowns"] for s in run.data["states"]), 2)
        # Only the winner's on the winner screen; both are in the lobby and the next game, with no wins.
        end = run.first("state", state="EndWinner")["tick"]
        self.assertEqual([p["drawn"] for p in run.state_at(end)["players"]], [True, False])
        for tick in (run.last("state", state="Lobby")["tick"], run.ticks):
            self.assertEqual([(p["drawn"], p["wins"]) for p in run.state_at(tick)["players"]], [(True, 0), (True, 0)])

    def test_from_the_lobby_by_the_raft(self):
        run = rt.run("lobby_raft_start")
        self.assertEqual(states(run)[:2], [("Lobby", 0), ("RoundWarmup", 1)])
        self.check(run)

    def test_flies_and_back(self):
        run = rt.run("flies", tag="lifecycle")
        self.assertEqual(states(run)[-1], ("Lobby", 0))
        self.check(run)

    def test_what_players_carry_into_a_round(self):
        run = rt.run("round_change")
        self.check(run)
        next_round = run.first("state", state="RoundWarmup")["tick"]
        # The way they face: p2's last hop was left; p1's left then up, which doesn't turn a player.
        for tick in (next_round - 1, next_round, next_round + 1):
            self.assertEqual([p["facing_left"] for p in run.state_at(tick)["players"]], [True, True], tick)
        # Not a press made while out: p1 pressed up after its death, and hops only on its press in the countdown.
        death = run.first("death", controller=1)["tick"]
        hops = [e for e in run.events("hop", controller=1) if e["tick"] > death]
        self.assertEqual(len(hops), 1, hops)
        self.assertGreater(hops[0]["tick"], next_round + 10)


class Sessions(Lifecycle):
    def test_new_local_games(self):
        run = rt.run("new_games")
        self.assertEqual(states(run), [("Round", 1), ("RoundCooldown", 1), ("Lobby", 0), ("Round", 1)])
        self.check(run)
        self.assertEqual(run.state_at(149)["corpses"], 1)
        # Each new game drops everyone (the second is a lobby from a lobby: the same scene, but not the same game),
        # and their devices join them again on the next press.
        for tick in (150, 260):
            self.assertEqual(len(run.state_at(tick - 1)["players"]), 2, tick)
            self.assertEqual(run.state_at(tick)["players"], [], tick)
        for controller in (1, 2):
            self.assertEqual([e["tick"] for e in run.events("leave", controller=controller)], [150, 260])
            self.assertEqual(len(run.events("join", controller=controller)), 3)
        # And plays on: the new game's round 1.
        self.assertEqual([p["wins"] for p in run.state_at(340)["players"]], [0, 0])
        self.assertGreater(run.last("hop", controller=1)["tick"], 340)

    def test_a_new_game_in_the_middle_of_flies(self):
        run = rt.run(with_lines("flies", "flies_lobby", ["at 700 lobby"], 760))
        self.assertGreater(run.state_at(699)["flies"], 0)
        self.assertEqual(states(run), [("FliesWarmup", 255), ("Flies", 255), ("Lobby", 0)])
        self.check(run)
        self.assertEqual(run.state_at(700)["players"], [])

    def test_a_networked_game(self):
        run = rt.run("net_loopback", tag="lifecycle")
        self.assertEqual(states(run)[:2], [("Lobby", 0), ("RoundWarmup", 1)])
        self.check(run)

    def test_a_lost_session_leaves_a_working_local_game(self):
        # As test_net's: the coordinator stops dead, here in the middle of round 1, and this window falls back to a
        # local lobby. Its player joins again by pressing, then plays a round.
        path = with_lines("net_loopback", "lost_session", ["at 1200 start_round 1"])
        run = rt.run(path, extra_args=["--net", "1", "-c", "net_stop 0 11"])
        self.assertTrue(run.data["states"][660]["state"] == "Round", run.format())
        fell_back = run.first("leave", controller=1)["tick"]
        self.assertEqual(run.state_at(fell_back)["state"], "Lobby")
        self.assertEqual(run.state_at(fell_back)["players"], [])
        self.check(run)
        self.assertEqual(run.state_at(1200)["state"], "Round")
        self.assertGreater(run.last("hop", controller=1)["tick"], 1200)

    def test_leaving_a_networked_game_for_a_local_one(self):
        # In the middle of its first round, by each way there is. A local lobby with nobody in it, then a local round
        # with none of the session's left (its bot's player, its crowd).
        for command in ("net_leave", "lobby", "new"):
            with self.subTest(command):
                lines = ["at 700 " + command, "at 800 start_round 2"]
                run = rt.run(with_lines("net_loopback", "leave_by_" + command, lines))
                self.assertEqual(run.state_at(699)["state"], "Round")
                self.assertEqual(run.state_at(700)["players"], [])
                self.assertEqual(states(run)[:5], [("Lobby", 0), ("RoundWarmup", 1), ("Round", 1), ("Lobby", 0), ("Round", 1)])
                self.assertEqual([p["play"] for p in run.state_at(800)["players"]], ["Playing"])
                self.check(run)

    def check_hosting(self, scene, ticks):
        """The scene played as it is, and again with its game made a networked one part way through, from each tick:
        until someone joins, nothing's different."""
        plain = rt.run(scene, tag="plain")
        for tick in ticks:
            state = plain.state_at(tick)
            with self.subTest("%s at %d: %s" % (scene, tick, state["state"])):
                run = rt.run(with_lines(scene, "host_%s_%d" % (scene, tick), ["at %d net_host 0" % tick]))
                self.assertTrue(run.data["net"]["joined"])
                for key in ("events", "states", "map"):
                    self.assertEqual(run.data[key], plain.data[key], key)

    def test_hosting_from_anywhere_in_a_game(self):
        # The countdown, the round, its cooldown, the winner screen and the lobby after it.
        plain = rt.run("game_winner", tag="phases")
        ticks = []
        for state in ("RoundWarmup", "Round", "RoundCooldown", "EndWinner", "Lobby"):
            ticks.append(plain.last("state", state=state)["tick"] + 5)
        self.check_hosting("game_winner", ticks)

    def test_hosting_from_the_lobby(self):
        # Once both players are in, on the raft, and as it leaves. (Not before: online, the press that joins a player
        # doesn't hop them too, as nobody else has them yet.)
        self.check_hosting("lobby_raft_start", [45, 100, 380])

    def test_hosting_with_bots(self):
        self.check_hosting("bots", [200])

    def test_commands_that_change_the_game_are_refused_online(self):
        # In the session's lobby and in its first round: the run is the plain one.
        commands = ["win", "min_players 1", "invincible", "skin 0 duck", "start_round 2", "flies 2",
                    "arena core/tests/arenas/test.txt", "goto car_death", "play car_death", "goto title"]
        lines = []
        for tick in (5, 700):
            for command in commands:
                lines.append("at %d %s" % (tick, command))
        plain = rt.run("net_loopback", tag="plain")
        run = rt.run(with_lines("net_loopback", "refused_online", lines))
        for key in ("events", "states", "map", "net"):
            self.assertEqual(run.data[key], plain.data[key], key)

    def test_the_menu_while_the_round_changes(self):
        # Behind the menu a networked game goes on, and the camera and the scene with it.
        run = rt.run("net_menu")
        opened, closed = 2300, 3150
        self.assertEqual([s["tick"] for s in run.data["states"] if s["menu"]], list(range(opened, closed)))
        self.assertLess(run.state_at(opened)["screen_y"], -72)
        warmup = run.first("state", state="RoundWarmup", round=2)["tick"]
        self.assertTrue(opened < warmup < closed, warmup)
        self.check(run)
        # Up pressed in round 2 with the menu open, then twice after: only those hop (committed the tick after).
        hops = [e["tick"] for e in run.events("hop", controller=1) if e["tick"] > opened]
        self.assertEqual(hops, [3201, 3212])

    def test_the_menu_only_takes_the_input(self):
        # The same as not pressing anything: nothing else about the run changes.
        scene = "seed a\nticks 700\ncontrollers 1\nstart net\np1 20w300w10%s\n"
        with_menu = self.write("menu_open", scene % "w9w9a9w9d9w" + "at 325 menu on\n")
        idle = self.write("menu_idle", scene % "")
        with_menu, idle = rt.run(with_menu), rt.run(idle)
        self.assertTrue(with_menu.state_at(500)["menu"])
        for state in with_menu.data["states"] + idle.data["states"]:
            del state["menu"]
        for key in ("events", "states", "map", "net"):
            self.assertEqual(with_menu.data[key], idle.data[key], key)

    def write(self, name, text):
        os.makedirs(rt.OUT_ROOT, exist_ok=True)
        path = os.path.join(rt.OUT_ROOT, name + ".rtt")
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)
        return path


if __name__ == "__main__":
    unittest.main()
