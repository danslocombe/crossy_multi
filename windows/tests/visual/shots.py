"""Visual capture harness: named scenes with known-good seeds and scripted inputs, played in test mode (deterministic,
hidden window, no real input) with framebuffer captures, turned into contact sheets and before/after comparisons.

    python windows/tests/visual/shots.py list
    python windows/tests/visual/shots.py run [scene ...] [--tag NAME] [--set KEY=VALUE ...]
    python windows/tests/visual/shots.py compare TAG_A TAG_B [scene ...]
    python windows/tests/visual/shots.py find-crossing SEED [--hops N] [--max-wait N] [--step N] [--known T1,T2,...]

run writes tmp/shots/<tag>/<scene>/framebuffer_<tick>.png and a sheet tmp/shots/<tag>/<scene>.png (the scene's crop,
scaled, one cell per capture, labelled with the tick). --set adds `set KEY VALUE` console commands (config variants,
e.g. --set water_debug=true). compare writes tmp/shots/compare_<a>_<b>/<scene>.png: A's sheet, B's sheet, and the
pixels that differ in magenta, and prints how many captures differ. find-crossing searches the waits for a player
hopping up across a river on logs and prints a track for a scene.

Captures are the 160x160 framebuffer, before the screen shader, so no bloom or CRT. Build the game first:
    cargo build --manifest-path windows/Cargo.toml --no-default-features

Needs Pillow for the sheets (pip install pillow); without it, runs still write the frames.
"""

import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "functional"))
import rt  # noqa: E402

OUT_ROOT = os.path.join(rt.REPO, "tmp", "shots")


def every(first, last, step):
    ticks = []
    t = first
    while t <= last:
        ticks.append(t)
        t += step
    return ticks


# Scenes. presses: {controller: [(tick, buttons), ...]} with buttons from "wasdx". crop: (x, y, w, h) in
# framebuffer pixels for the sheet. Seeds are chosen for what's on the first screen; a map generation change
# moves things, so check the sheets after one.
SCENES = {
    "lobby_raft": {
        "about": "Lobby: p1 joins, walks onto the raft (splash), moves round on it (no splashes), walks off (push-off).",
        "seed": "rope1",
        "start": "lobby",
        "controllers": 1,
        "ticks": 240,
        "presses": {1: [(10, "w"), (25, "a"), (35, "a")] + [(45 + 10 * i, "s") for i in range(7)]
                       + [(130, "d"), (140, "d"), (150, "s"), (160, "a"), (170, "w"), (180, "w"), (190, "w"), (200, "w")]},
        "captures": [112, 114, 116, 120, 126, 134, 150, 170, 184, 190, 200, 220],
        "crop": (30, 86, 100, 64),
        "scale": 4,
    },
    "river_logs": {
        "about": "Round: two rivers full of logs on the first screen (seed r8), nobody moving. Wakes and river life.",
        "seed": "r8",
        "start": "round",
        "controllers": 2,
        "ticks": 400,
        "presses": {},
        "captures": every(40, 400, 40),
        "crop": (0, 12, 160, 72),
        "scale": 3,
    },
    "river_drown": {
        "about": "Round: p1 hops straight up into the river above the start and drowns (seed rt10); 3 players so the round goes on.",
        "seed": "rt10",
        "start": "round",
        "controllers": 3,
        "ticks": 160,
        "presses": {1: [(10 + 9 * i, "w") for i in range(6)]},
        "captures": [52, 54, 56, 58, 60, 64, 68, 74, 80, 90, 110, 140],
        "crop": (20, 56, 120, 48),
        "scale": 3,
    },
    "river_crossing": {
        "about": "Round: p1 hops up to the river above the start, onto a log (t262), then onto the next row's (t295) (seed rt10).",
        "seed": "rt10",
        "start": "round",
        "controllers": 3,
        "ticks": 340,
        # Filled in from find-crossing; see CROSSING below.
        "presses": {},
        "captures": [],
        "crop": (0, 56, 160, 48),
        "scale": 3,
    },
    "lobby_reflection": {
        "about": "Lobby with no players: the river's reflection band and the still raft.",
        "seed": "rope1",
        "start": "lobby",
        "controllers": 1,
        "ticks": 120,
        "presses": {},
        "captures": [60, 120],
        "crop": (0, 96, 160, 64),
        "scale": 3,
    },
}

# p1's hop ticks for river_crossing, from `shots.py find-crossing rt10`.
CROSSING = [10, 19, 28, 37, 262, 295]


def scene(name):
    s = dict(SCENES[name])
    if name == "river_crossing":
        s["presses"] = {1: [(t, "w") for t in CROSSING]}
        if CROSSING:
            # From just before the first hop onto a log.
            s["captures"] = every(CROSSING[4] - 4, min(CROSSING[-1] + 40, s["ticks"]), 6)
    return s


def track(presses):
    """A track string from [(tick, buttons)], ticks from 1."""
    out = []
    cur = 1
    for tick, buttons in sorted(presses):
        if tick < cur:
            raise ValueError("presses must be at least a tick apart: %s" % tick)
        if tick > cur:
            out.append(str(tick - cur))
        out.append(buttons)
        cur = tick + 1
    return "".join(out)


def write_rtt(s, path, sets):
    lines = ["# Generated by shots.py: " + s["about"],
             "seed %s" % s["seed"],
             "ticks %d" % s["ticks"],
             "controllers %d" % s["controllers"],
             "start %s" % s["start"]]
    for key, value in sets:
        lines.append("command set %s %s" % (key, value))
    for tick in s["captures"]:
        lines.append("capture %d" % tick)
    for c in range(1, s["controllers"] + 1):
        lines.append("p%d %s" % (c, track(s["presses"].get(c, []))))
    with open(path, "w") as f:
        f.write("\n".join(lines) + "\n")


def play(rtt_path, out_dir):
    """Runs an input file in test mode; returns the parsed JSON."""
    os.makedirs(out_dir, exist_ok=True)
    json_path = os.path.join(out_dir, "out.json")
    if os.path.exists(json_path):
        os.remove(json_path)
    exe = rt.binary()
    if not os.path.exists(exe):
        sys.exit("No game binary at %s; build it with\n    cargo build --manifest-path windows/Cargo.toml --no-default-features" % exe)
    proc = subprocess.run([exe, "--test", rtt_path, "--json", json_path], capture_output=True, text=True)
    if not os.path.exists(json_path):
        sys.exit("%s wrote no JSON (exit %d):\n%s" % (rtt_path, proc.returncode, proc.stdout[-2000:] + proc.stderr[-2000:]))
    with open(json_path) as f:
        data = json.load(f)
    if data.get("panic"):
        sys.exit("%s panicked: %s" % (rtt_path, data["panic"]))
    return data


def sheet(frames, crop, scale, path, columns=6):
    """Contact sheet of (label, image path) cropped and scaled. Returns False without Pillow."""
    try:
        from PIL import Image, ImageDraw
    except ImportError:
        return False
    x, y, w, h = crop
    cw, ch = w * scale, h * scale
    label_h = 12
    rows = (len(frames) + columns - 1) // columns
    cols = min(columns, len(frames))
    out = Image.new("RGB", (cols * (cw + 2), rows * (ch + label_h + 2)), (255, 255, 255))
    draw = ImageDraw.Draw(out)
    for i, (label, frame_path) in enumerate(frames):
        cx = (i % columns) * (cw + 2)
        cy = (i // columns) * (ch + label_h + 2)
        draw.text((cx + 2, cy), label, fill=(0, 0, 0))
        if frame_path and os.path.exists(frame_path):
            im = Image.open(frame_path).convert("RGB").crop((x, y, x + w, y + h)).resize((cw, ch), Image.NEAREST)
            out.paste(im, (cx, cy + label_h))
    out.save(path)
    return True


def run_scene(name, tag, sets):
    s = scene(name)
    if not s["captures"]:
        print("%s: no captures (river_crossing needs CROSSING from find-crossing)" % name)
        return
    out_dir = os.path.join(OUT_ROOT, tag, name)
    os.makedirs(out_dir, exist_ok=True)
    for f in os.listdir(out_dir):
        if f.startswith("framebuffer_"):
            os.remove(os.path.join(out_dir, f))
    rtt_path = os.path.join(out_dir, name + ".rtt")
    write_rtt(s, rtt_path, sets)
    data = play(rtt_path, out_dir)
    frames = [("t%d" % c["tick"], c["path"] if os.path.isabs(c["path"]) else os.path.join(rt.REPO, c["path"])) for c in data.get("captures", [])]
    sheet_path = os.path.join(OUT_ROOT, tag, name + ".png")
    made = sheet(frames, s["crop"], s["scale"], sheet_path)
    print("%s: %d captures -> %s" % (name, len(frames), sheet_path if made else out_dir))


def any_difference(v):
    """Pillow point(): any difference is full white."""
    return 255 if v else 0


def tick_label(filename):
    """t120 from framebuffer_000120.png."""
    return "t" + str(int(filename.split("_")[1].split(".")[0]))


def compare(tag_a, tag_b, names):
    try:
        from PIL import Image, ImageChops
    except ImportError:
        sys.exit("compare needs Pillow (pip install pillow)")
    out_dir = os.path.join(OUT_ROOT, "compare_%s_%s" % (tag_a, tag_b))
    os.makedirs(out_dir, exist_ok=True)
    for name in names:
        s = scene(name)
        dir_a = os.path.join(OUT_ROOT, tag_a, name)
        dir_b = os.path.join(OUT_ROOT, tag_b, name)
        if not os.path.isdir(dir_a) or not os.path.isdir(dir_b):
            print("%s: missing in %s or %s" % (name, tag_a, tag_b))
            continue
        files = sorted(f for f in os.listdir(dir_a) if f.startswith("framebuffer_"))
        differ = 0
        diff_frames = []
        for f in files:
            pa = os.path.join(dir_a, f)
            pb = os.path.join(dir_b, f)
            if not os.path.exists(pb):
                continue
            a = Image.open(pa).convert("RGB")
            b = Image.open(pb).convert("RGB")
            d = ImageChops.difference(a, b).convert("L").point(any_difference)
            if d.getbbox():
                differ += 1
            mask = Image.new("RGB", a.size, (255, 0, 255))
            highlighted = Image.composite(mask, b, d)
            diff_path = os.path.join(out_dir, "%s_diff_%s" % (name, f))
            highlighted.save(diff_path)
            diff_frames.append((f, pa, pb, diff_path))
        frames = []
        for f, pa, pb, pd in diff_frames:
            frames.append((tick_label(f) + " " + tag_a, pa))
        for f, pa, pb, pd in diff_frames:
            frames.append((tick_label(f) + " " + tag_b, pb))
        for f, pa, pb, pd in diff_frames:
            frames.append((tick_label(f) + " diff", pd))
        sheet(frames, s["crop"], s["scale"], os.path.join(out_dir, name + ".png"), columns=max(1, len(diff_frames)))
        print("%s: %d of %d captures differ -> %s" % (name, differ, len(files), os.path.join(out_dir, name + ".png")))


def find_crossing(seed, hops, max_wait, step, known):
    """Greedy: for each hop up, the shortest wait after the last landing that p1 survives. Prints the hop ticks."""
    work = os.path.join(OUT_ROOT, "find_crossing")
    os.makedirs(work, exist_ok=True)
    hop_ticks = list(known)
    first = 10
    for hop in range(len(hop_ticks), hops):
        start = first if not hop_ticks else hop_ticks[-1] + 9
        found = None
        for wait in range(0, max_wait + 1, step):
            t = start + wait
            ticks = t + 20
            s = {"about": "find-crossing", "seed": seed, "start": "round", "controllers": 3, "ticks": ticks,
                 "presses": {1: [(x, "w") for x in hop_ticks + [t]]}, "captures": []}
            rtt_path = os.path.join(work, "try.rtt")
            write_rtt(s, rtt_path, [])
            data = play(rtt_path, work)
            hops_done = [e for e in data["events"] if e["type"] == "hop" and e["controller"] == 1]
            deaths = [e for e in data["events"] if e["type"] == "death" and e["controller"] == 1]
            if deaths or len(hops_done) < len(hop_ticks) + 1:
                continue
            # A hop onto a log has no tile to go to (to is null).
            landed = hops_done[-1]["to"]
            found = t
            if landed is None:
                print("hop %d at tick %d -> a log" % (hop + 1, t))
            else:
                rows = {}
                for r in data["map"]["1"]:
                    rows[r["y"]] = r["type"]
                print("hop %d at tick %d -> %s (%s)" % (hop + 1, t, landed, rows.get(landed[1], "?")))
            break
        if found is None:
            print("hop %d: no wait up to %d survives; stopping" % (hop + 1, max_wait))
            break
        hop_ticks.append(found)
    print("CROSSING = %s" % hop_ticks)


def main(argv):
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__)
        return
    cmd = argv[0]
    args = argv[1:]
    if cmd == "list":
        for name in SCENES:
            print("%-18s %s" % (name, SCENES[name]["about"]))
        return
    if cmd == "run":
        tag = "latest"
        sets = []
        names = []
        i = 0
        while i < len(args):
            if args[i] == "--tag":
                tag = args[i + 1]
                i += 2
            elif args[i] == "--set":
                key, _, value = args[i + 1].partition("=")
                sets.append((key, value or "true"))
                i += 2
            else:
                names.append(args[i])
                i += 1
        for name in names or list(SCENES):
            if name not in SCENES:
                sys.exit("Unknown scene %s; see `shots.py list`" % name)
            run_scene(name, tag, sets)
        return
    if cmd == "compare":
        if len(args) < 2:
            sys.exit("compare TAG_A TAG_B [scene ...]")
        compare(args[0], args[1], args[2:] or list(SCENES))
        return
    if cmd == "find-crossing":
        seed = args[0]
        hops = 4
        max_wait = 360
        step = 6
        known = []
        i = 1
        while i < len(args):
            if args[i] == "--hops":
                hops = int(args[i + 1])
            elif args[i] == "--max-wait":
                max_wait = int(args[i + 1])
            elif args[i] == "--known":
                known = [int(x) for x in args[i + 1].split(",")]
            elif args[i] == "--step":
                step = int(args[i + 1])
            i += 2
        find_crossing(seed, hops, max_wait, step, known)
        return
    sys.exit("Unknown command %s" % cmd)


if __name__ == "__main__":
    main(sys.argv[1:])
