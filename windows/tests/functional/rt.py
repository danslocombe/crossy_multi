"""Functional test helpers: run the game on a scene (.rtt) and query the JSON it writes.

See docs/functional-tests-spec.md and docs/scenes.md. Scenes live in windows/tests/scenes and are found by name.
Standard library only.

    import rt
    run = rt.run("car_death")
    death = run.first("death", controller=1)

From the command line, print what happens in a scene (for writing tests):

    python windows/tests/functional/rt.py car_death
"""

import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.normpath(os.path.join(HERE, "..", "..", ".."))
# Scene files (.rtt), shared with goto/play and the visual runner. See docs/scenes.md.
SCENES = os.path.normpath(os.path.join(HERE, "..", "scenes"))
OUT_ROOT = os.path.join(REPO, "tmp", "functional")


def binary():
    """The game binary: $RT_BINARY, or the debug build. Build it with
    cargo build --manifest-path windows/Cargo.toml --no-default-features"""
    path = os.environ.get("RT_BINARY")
    if path:
        return path
    name = "roadtoads.exe" if os.name == "nt" else "roadtoads"
    return os.path.join(REPO, "windows", "target", "debug", name)


def resolve(path):
    """A scene path: as given if it exists, otherwise a scene in windows/tests/scenes (with or without .rtt)."""
    if os.path.exists(path):
        return os.path.abspath(path)
    if not path.endswith(".rtt"):
        path = path + ".rtt"
    return os.path.join(SCENES, path)


class RunFailed(AssertionError):
    pass


def run(path, ticks_per_frame=16, extra_args=None, tag=None):
    """Plays an input file and returns its Run. Raises RunFailed (a test failure) if the game exits badly,
    including on a panic."""
    path = resolve(path)
    name = os.path.splitext(os.path.basename(path))[0]
    if tag:
        name = name + "_" + tag
    out_dir = os.path.join(OUT_ROOT, name)
    os.makedirs(out_dir, exist_ok=True)
    json_path = os.path.join(out_dir, "out.json")
    if os.path.exists(json_path):
        os.remove(json_path)

    exe = binary()
    if not os.path.exists(exe):
        raise RunFailed("No game binary at %s; build it with\n"
                        "  cargo build --manifest-path windows/Cargo.toml --no-default-features" % exe)

    args = [exe, "--test", path, "--json", json_path, "--ticks-per-frame", str(ticks_per_frame)]
    if extra_args:
        args += extra_args

    proc = subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          text=True, encoding="utf-8", errors="replace", cwd=REPO)
    output = proc.stdout
    with open(os.path.join(out_dir, "output.txt"), "w", encoding="utf-8") as f:
        f.write(output)

    data = None
    if os.path.exists(json_path):
        with open(json_path, encoding="utf-8") as f:
            data = json.load(f)

    if proc.returncode != 0 or data is None or not data.get("completed"):
        lines = output.splitlines()
        message = "%s failed (exit code %s)" % (path, proc.returncode)
        if data is not None and data.get("panic"):
            message += "\npanic: %s (after tick %s)" % (data["panic"], data.get("last_tick"))
            message += "\nlast events:\n" + format_events(data["events"][-15:])
        message += "\nlast output:\n" + "\n".join(lines[-25:])
        message += "\nfull output: %s" % os.path.join(out_dir, "output.txt")
        raise RunFailed(message)

    return Run(data, out_dir)


class Run:
    def __init__(self, data, out_dir):
        self.data = data
        self.out_dir = out_dir
        self.ticks = data["ticks"]

    def events(self, type=None, **fields):
        """Events, optionally filtered by type and field values, in tick order."""
        found = []
        for e in self.data["events"]:
            if type is not None and e["type"] != type:
                continue
            match = True
            for k, v in fields.items():
                if e.get(k) != v:
                    match = False
                    break
            if match:
                found.append(e)
        return found

    def first(self, type=None, **fields):
        """The first matching event, or None."""
        found = self.events(type, **fields)
        return found[0] if found else None

    def last(self, type=None, **fields):
        """The last matching event, or None."""
        found = self.events(type, **fields)
        return found[-1] if found else None

    def state_at(self, tick):
        """The recorded state after `tick` (the latest recorded at or before it with --state-every)."""
        best = None
        for s in self.data["states"]:
            if s["tick"] <= tick:
                best = s
            else:
                break
        if best is None:
            raise KeyError("no state recorded at or before tick %d" % tick)
        return best

    def player_at(self, tick, controller):
        """Controller's player in the state after `tick`, or None if it has none."""
        for p in self.state_at(tick)["players"]:
            if p["controller"] == controller:
                return p
        return None

    def rows(self, round):
        """{y: row type} for the rows seen on screen in a round (0 is the lobby)."""
        result = {}
        for row in self.data["map"].get(str(round), []):
            result[row["y"]] = row["type"]
        return result

    def format(self):
        return format_events(self.data["events"])


def comparable(data):
    """The parts of the JSON that must not depend on how the run was driven."""
    data = dict(data)
    for key in ("ticks_per_frame", "captures"):
        data.pop(key, None)
    return data


def assert_same(path, ticks_per_frame=16):
    """Runs at 1 tick per frame and at ticks_per_frame, and fails if the results differ."""
    a = run(path, ticks_per_frame=1, tag="tpf1")
    b = run(path, ticks_per_frame=ticks_per_frame, tag="tpf%d" % ticks_per_frame)
    if comparable(a.data) != comparable(b.data):
        raise AssertionError("%s gives different results at 1 and %d ticks per frame (see %s and %s)"
                             % (path, ticks_per_frame, a.out_dir, b.out_dir))


def assert_deterministic(path):
    """Runs twice and fails if the results differ."""
    a = run(path, tag="run1")
    b = run(path, tag="run2")
    if comparable(a.data) != comparable(b.data):
        raise AssertionError("%s is not deterministic (see %s and %s)" % (path, a.out_dir, b.out_dir))


def format_pos(pos):
    if pos is None:
        return "(log)"
    return "(%d,%d)" % (pos[0], pos[1])


def format_from(e, key, prefix):
    """Who an event's `key` (from, by) is: a controller (pN), a bot (botN, from `key`_player), or nobody ("")."""
    if e.get(key) is not None:
        return "%sp%d" % (prefix, e[key])
    if e.get(key + "_player") is not None:
        return "%sbot%d" % (prefix, e[key + "_player"])
    return ""


def format_event(e):
    t = e["type"]
    if e.get("controller") is not None:
        who = "p%d " % e["controller"]
    elif "player" in e:
        who = "bot%d " % e["player"]
    else:
        who = ""
    if t == "state":
        detail = "%s (round %d)" % (e["state"], e["round"])
    elif t in ("join", "leave"):
        detail = "%s (player %d)" % (t, e["player_id"])
    elif t == "hop":
        detail = "hop %s->%s" % (format_pos(e["from"]), format_pos(e["to"]))
    elif t == "slide":
        detail = "slide %s->%s" % (format_pos(e["from"]), format_pos(e["to"]))
    elif t == "push":
        detail = "pushed by %s" % ("p%d" % e["by"] if e["by"] is not None else "?")
    elif t == "death":
        detail = "death %s %s" % (e["cause"], format_pos(e["pos"]))
        if e.get("moving_to") is not None:
            detail += " (hopping to %s)" % format_pos(e["moving_to"])
    elif t == "round_won":
        detail = "won the round (%d wins)" % e["wins"]
    elif t == "game_won":
        detail = "won the game"
    elif t == "skin":
        detail = "skin %s" % e["skin"]
    elif t == "fly":
        detail = "ate a fly %s" % format_pos(e["pos"])
    elif t == "prize":
        detail = "took the prize %s%s" % (format_pos(e["pos"]), format_from(e, "from", " from "))
    elif t == "yank":
        detail = "yanked %s->%s by %s" % (format_pos(e["from"]), format_pos(e["to"]), format_from(e, "by", "") or "a wall")
    else:
        detail = t
    return "t=%-6d %s%s" % (e["tick"], who, detail)


def format_events(events):
    return "\n".join(format_event(e) for e in events)


def format_map(data):
    lines = []
    for round, rows in sorted(data["map"].items(), key=lambda kv: int(kv[0])):
        lines.append("round %s:" % round)
        for row in rows:
            lines.append("  y=%-4d %s" % (row["y"], row["type"]))
    return "\n".join(lines)


def main():
    import argparse
    parser = argparse.ArgumentParser(description="Play a .rtt input file and print what happens.")
    parser.add_argument("file")
    parser.add_argument("--ticks-per-frame", type=int, default=16)
    parser.add_argument("--map", action="store_true", help="also print the rows seen on screen")
    args = parser.parse_args()

    r = run(args.file, ticks_per_frame=args.ticks_per_frame)
    print(r.format())
    if args.map:
        print(format_map(r.data))
    for name, tick in r.data["marks"].items():
        print("mark %s: %s" % (name, "never" if tick is None else "t=%d" % tick))
    print("json: %s" % os.path.join(r.out_dir, "out.json"))


if __name__ == "__main__":
    try:
        main()
    except RunFailed as e:
        print(e)
        sys.exit(1)
