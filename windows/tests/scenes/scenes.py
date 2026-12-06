"""Scene runner: plays scenes (windows/tests/scenes/*.rtt) in test mode with captures at marks, and compares runs.
See docs/scenes.md.

    python windows/tests/scenes/scenes.py list
    python windows/tests/scenes/scenes.py run SCENE [SCENE ...] [--capture MARKS] [--screen] [--region X,Y,W,H]
                                          [--tag TAG] [--set KEY=VALUE ...] [--ticks-per-frame N] [--sheet]
    python windows/tests/scenes/scenes.py compare TAG_A TAG_B [SCENE ...] [--sheet]
    python windows/tests/scenes/scenes.py find-crossing SEED [--hops N] [--max-wait N] [--step N] [--known T1,T2,...]

run plays each scene and saves captures to tmp/scenes/<tag>/<scene>/ (<mark>[_N].<class>.png), printing what was
captured, when each mark landed, and any mark that never happened. --capture is a comma separated list of marks,
each optionally +N ticks after (drown,drown+8); default all the scene's marks. --screen captures after the screen
shader (1000x800) instead of the 160x160 framebuffer. --region crops (framebuffer pixels). --set adds `set KEY VALUE`
console commands (config variants). --ticks-per-frame draws every N ticks (test mode's default is 16; use 1 for
effects that depend on the last frame drawn, like the heat haze). --sheet also writes a contact sheet
tmp/scenes/<tag>/<scene>.png.

compare reports, per capture in both runs, how many pixels differ and where, in text. --sheet adds
tmp/scenes/compare_<a>_<b>/<scene>.png: the changed captures only (A, B, changes in magenta), cropped to the changes.

Text first: look at an image only when the numbers say something changed that you didn't expect.

Build the game first: cargo build --manifest-path windows/Cargo.toml --no-default-features
Pillow (pip install pillow) is needed for pixel counts and sheets; without it compare only says same or different.
"""

import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "functional"))
import rt  # noqa: E402

OUT_ROOT = os.path.join(rt.REPO, "tmp", "scenes")
SHEET_MAX_WIDTH = 1200


def scene_names():
    names = []
    for f in sorted(os.listdir(HERE)):
        if f.endswith(".rtt"):
            names.append(f[:-4])
    return names


def scene_info(name):
    """(first comment line, [mark lines]) of a scene file."""
    about = ""
    marks = []
    with open(os.path.join(HERE, name + ".rtt")) as f:
        for line in f:
            line = line.strip()
            if line.startswith("#") and not about:
                about = line.lstrip("# ")
            if line.startswith("mark "):
                marks.append(line.split("#")[0].strip()[5:])
    return about, marks


def play(rtt_path, out_dir, capture, screen, region, sets, ticks_per_frame=None):
    """Runs a scene in test mode; returns the parsed JSON."""
    os.makedirs(out_dir, exist_ok=True)
    for f in os.listdir(out_dir):
        if f.endswith(".png") or f == "out.json":
            os.remove(os.path.join(out_dir, f))
    json_path = os.path.join(out_dir, "out.json")
    exe = rt.binary()
    if not os.path.exists(exe):
        sys.exit("No game binary at %s; build it with\n    cargo build --manifest-path windows/Cargo.toml --no-default-features" % exe)
    cmd = [exe, "--test", rtt_path, "--json", json_path]
    if capture:
        cmd += ["--capture", capture]
    if screen:
        cmd.append("--screen")
    if region:
        cmd += ["--region", region]
    if ticks_per_frame:
        cmd += ["--ticks-per-frame", str(ticks_per_frame)]
    if sets:
        cmd.append("-c")
        for key, value in sets:
            cmd.append("set %s %s" % (key, value))
    proc = subprocess.run(cmd, capture_output=True, text=True)
    if not os.path.exists(json_path):
        sys.exit("%s wrote no JSON (exit %d):\n%s" % (rtt_path, proc.returncode, (proc.stdout + proc.stderr)[-3000:]))
    with open(json_path) as f:
        data = json.load(f)
    if data.get("panic"):
        sys.exit("%s panicked: %s" % (rtt_path, data["panic"]))
    return data


def capture_file(path):
    return path if os.path.isabs(path) else os.path.join(rt.REPO, path)


def sheet(cells, path, scale):
    """Contact sheet of (label, image path, crop box or None), scaled, wrapped to SHEET_MAX_WIDTH. False without Pillow."""
    try:
        from PIL import Image, ImageDraw
    except ImportError:
        return False
    images = []
    for label, image_path, box in cells:
        im = Image.open(image_path).convert("RGB")
        if box:
            # Clamped to the image, so a change at the edge doesn't pad the crop with black.
            im = im.crop((max(0, box[0]), max(0, box[1]), min(im.width, box[2]), min(im.height, box[3])))
        if scale != 1:
            im = im.resize((im.width * scale, im.height * scale), Image.NEAREST)
        images.append((label, im))
    if not images:
        return False
    cell_w = max(im.width for _, im in images)
    cell_h = max(im.height for _, im in images)
    label_h = 12
    columns = max(1, min(len(images), SHEET_MAX_WIDTH // (cell_w + 2)))
    rows = (len(images) + columns - 1) // columns
    out = Image.new("RGB", (columns * (cell_w + 2), rows * (cell_h + label_h + 2)), (255, 255, 255))
    draw = ImageDraw.Draw(out)
    for i, (label, im) in enumerate(images):
        x = (i % columns) * (cell_w + 2)
        y = (i // columns) * (cell_h + label_h + 2)
        draw.text((x + 2, y), label, fill=(0, 0, 0))
        out.paste(im, (x, y + label_h))
    out.save(path)
    return True


def run_scene(name, tag, capture, screen, region, sets, make_sheet, ticks_per_frame=None):
    rtt_path = os.path.join(HERE, name + ".rtt")
    if not os.path.exists(rtt_path):
        sys.exit("No scene %s; see `scenes.py list`" % name)
    about, marks = scene_info(name)
    if capture is None:
        capture = "all" if marks else None
    out_dir = os.path.join(OUT_ROOT, tag, name)
    data = play(rtt_path, out_dir, capture, screen, region, sets, ticks_per_frame)

    mark_text = []
    for mark, tick in data["marks"].items():
        mark_text.append("%s=%s" % (mark, "never" if tick is None else "t%d" % tick))
    print("%s: marks %s" % (name, ", ".join(mark_text) if mark_text else "none"))
    for c in data["captures"]:
        print("  %-14s t%-5d %s" % (c["capture"], c["tick"], os.path.relpath(capture_file(c["path"]), rt.REPO)))
    for missing in data["missing_captures"]:
        print("  %-14s MISSING (mark never happened, or after the last tick)" % missing)

    if make_sheet and data["captures"]:
        cells = []
        for c in data["captures"]:
            cells.append(("%s t%d" % (c["capture"], c["tick"]), capture_file(c["path"]), None))
        sheet_path = os.path.join(OUT_ROOT, tag, name + ".png")
        scale = 1 if screen else 3
        if sheet(cells, sheet_path, scale):
            print("  sheet %s" % os.path.relpath(sheet_path, rt.REPO))


def any_difference(v):
    """Pillow point(): any difference is full white."""
    return 255 if v else 0


def difference(path_a, path_b):
    """(changed pixel count, bounding box or None), or (None, None) without Pillow if the files differ."""
    try:
        from PIL import Image, ImageChops
    except ImportError:
        with open(path_a, "rb") as fa, open(path_b, "rb") as fb:
            if fa.read() == fb.read():
                return 0, None
        return None, None
    a = Image.open(path_a).convert("RGB")
    b = Image.open(path_b).convert("RGB")
    if a.size != b.size:
        return a.width * a.height, (0, 0, a.width, a.height)
    mask = ImageChops.difference(a, b).convert("L").point(any_difference)
    box = mask.getbbox()
    if not box:
        return 0, None
    return mask.histogram()[255], box


def highlight(path_a, path_b, out_path):
    from PIL import Image, ImageChops
    a = Image.open(path_a).convert("RGB")
    b = Image.open(path_b).convert("RGB")
    mask = ImageChops.difference(a, b).convert("L").point(any_difference)
    Image.composite(Image.new("RGB", b.size, (255, 0, 255)), b, mask).save(out_path)


def compare(tag_a, tag_b, names, make_sheet):
    out_dir = os.path.join(OUT_ROOT, "compare_%s_%s" % (tag_a, tag_b))
    if not names:
        names = []
        for name in scene_names():
            if os.path.isdir(os.path.join(OUT_ROOT, tag_a, name)) and os.path.isdir(os.path.join(OUT_ROOT, tag_b, name)):
                names.append(name)
    for name in names:
        dir_a = os.path.join(OUT_ROOT, tag_a, name)
        dir_b = os.path.join(OUT_ROOT, tag_b, name)
        if not os.path.isdir(dir_a) or not os.path.isdir(dir_b):
            print("%s: not in both %s and %s" % (name, tag_a, tag_b))
            continue
        files = sorted(f for f in os.listdir(dir_a) if f.endswith(".png"))
        changed = []
        lines = []
        for f in files:
            pb = os.path.join(dir_b, f)
            if not os.path.exists(pb):
                lines.append("  %-24s only in %s" % (f, tag_a))
                continue
            count, box = difference(os.path.join(dir_a, f), pb)
            if count == 0:
                continue
            if count is None:
                lines.append("  %-24s differs" % f)
            else:
                lines.append("  %-24s %5d px changed in (%d,%d)-(%d,%d)" % (f, count, box[0], box[1], box[2], box[3]))
            changed.append((f, box))
        print("%s: %d of %d captures changed" % (name, len(changed), len(files)))
        for line in lines:
            print(line)

        if make_sheet and changed:
            os.makedirs(out_dir, exist_ok=True)
            cells = []
            for f, box in changed:
                pa = os.path.join(dir_a, f)
                pb = os.path.join(dir_b, f)
                diff_path = os.path.join(out_dir, "%s_%s" % (name, f))
                highlight(pa, pb, diff_path)
                crop = None
                if box:
                    margin = 8
                    crop = (max(0, box[0] - margin), max(0, box[1] - margin), box[2] + margin, box[3] + margin)
                label = f.rsplit(".", 2)[0]
                cells.append(("%s %s" % (label, tag_a), pa, crop))
                cells.append(("%s %s" % (label, tag_b), pb, crop))
                cells.append(("%s changed" % label, diff_path, crop))
            scale = 1 if ".screen." in changed[0][0] else 3
            sheet_path = os.path.join(out_dir, name + ".png")
            if sheet(cells, sheet_path, scale):
                print("  sheet %s" % os.path.relpath(sheet_path, rt.REPO))


def track(presses):
    """A track string from [(tick, buttons)], ticks from 1."""
    out = []
    cur = 1
    for tick, buttons in sorted(presses):
        if tick > cur:
            out.append(str(tick - cur))
        out.append(buttons)
        cur = tick + 1
    return "".join(out)


def find_crossing(seed, hops, max_wait, step, known):
    """Greedy: for each hop up, the shortest wait after the last that p1 survives. Prints the hop ticks."""
    work = os.path.join(OUT_ROOT, "find_crossing")
    os.makedirs(work, exist_ok=True)
    hop_ticks = list(known)
    for hop in range(len(hop_ticks), hops):
        start = 10 if not hop_ticks else hop_ticks[-1] + 9
        found = None
        for wait in range(0, max_wait + 1, step):
            t = start + wait
            rtt_path = os.path.join(work, "try.rtt")
            with open(rtt_path, "w") as f:
                f.write("seed %s\nticks %d\ncontrollers 3\nstart round\np1 %s\n" % (seed, t + 20, track([(x, "w") for x in hop_ticks + [t]])))
            data = play(rtt_path, work, None, False, None, [])
            hops_done = [e for e in data["events"] if e["type"] == "hop" and e["controller"] == 1]
            deaths = [e for e in data["events"] if e["type"] == "death" and e["controller"] == 1]
            if deaths or len(hops_done) < len(hop_ticks) + 1:
                continue
            found = t
            landed = hops_done[-1]["to"]
            print("hop %d at tick %d -> %s" % (hop + 1, t, "a log" if landed is None else landed))
            break
        if found is None:
            print("hop %d: no wait up to %d survives; stopping" % (hop + 1, max_wait))
            break
        hop_ticks.append(found)
    print("hop ticks: %s" % hop_ticks)
    print("track: p1 %s" % track([(x, "w") for x in hop_ticks]))


def main(argv):
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__)
        return
    cmd = argv[0]
    args = argv[1:]
    if cmd == "list":
        for name in scene_names():
            about, marks = scene_info(name)
            print("%-18s %s" % (name, about))
            for mark in marks:
                print("%-18s   mark %s" % ("", mark))
        return
    if cmd == "run":
        names = []
        tag = "latest"
        capture = None
        screen = False
        region = None
        sets = []
        make_sheet = False
        ticks_per_frame = None
        i = 0
        while i < len(args):
            a = args[i]
            if a == "--tag":
                tag = args[i + 1]
                i += 2
            elif a == "--capture":
                capture = args[i + 1]
                i += 2
            elif a == "--screen":
                screen = True
                i += 1
            elif a == "--region":
                region = args[i + 1]
                i += 2
            elif a == "--set":
                key, _, value = args[i + 1].partition("=")
                sets.append((key, value or "true"))
                i += 2
            elif a == "--ticks-per-frame":
                ticks_per_frame = int(args[i + 1])
                i += 2
            elif a == "--sheet":
                make_sheet = True
                i += 1
            else:
                names.append(a)
                i += 1
        if not names:
            sys.exit("run SCENE [SCENE ...]; see `scenes.py list`")
        for name in names:
            run_scene(name, tag, capture, screen, region, sets, make_sheet, ticks_per_frame)
        return
    if cmd == "compare":
        positional = [a for a in args if not a.startswith("--")]
        if len(positional) < 2:
            sys.exit("compare TAG_A TAG_B [SCENE ...] [--sheet]")
        compare(positional[0], positional[1], positional[2:], "--sheet" in args)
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
            elif args[i] == "--step":
                step = int(args[i + 1])
            elif args[i] == "--known":
                known = [int(x) for x in args[i + 1].split(",")]
            i += 2
        find_crossing(seed, hops, max_wait, step, known)
        return
    sys.exit("Unknown command %s" % cmd)


if __name__ == "__main__":
    main(sys.argv[1:])
