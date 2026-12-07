#!/usr/bin/env python3
"""Rewrite hex colours in windows/config/*.ini as palette names or lerp(...) blends of them.

Config colours are palette names (the colours in windows/src/main.rs, NAMED_COLORS in config_types.rs) and nested
`lerp(A, B, t)` of them, so the game's look comes from a small palette, as in Crunda (whose
scripts/find_color_lerps.py this is ported from). This finds the closest blend of palette colours for each hex value
(6 digits, no `#`: `#` starts a comment) and replaces it, or with --dry-run just reports.

Modes (`--colors`):
    2     a single two-colour blend: lerp(A, B, t)
    auto  two colours if within --tolerance, otherwise three
    3     a nested three-colour blend: lerp(lerp(A, B, t1), C, t2)

Only active config lines are touched; comment lines are left alone. A hex value that is exactly a palette colour
becomes its name.

Usage:
    python scripts/find_color_lerps.py --dry-run
    python scripts/find_color_lerps.py --colors auto --tolerance 8
    python scripts/find_color_lerps.py <hex>          # just print the closest blend of one colour
"""

import argparse
import re
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
PALETTE_SOURCE = REPO_ROOT / "windows" / "src" / "main.rs"
CONFIG_GLOB = "windows/config/*.ini"

# The characters' colours name skins (Skin::color); blends of them for anything else (water as a lerp of SNAKE) would
# make the config hard to read, so they're left out of fitting. Config can still use them by hand.
CHARACTER_COLORS = {"FROG", "BIRD", "SNAKE", "DUCK", "MOUSE", "WOSH", "FROG_ALT", "FROG_3", "SAUSAGE"}

# pub const NAME: raylib_sys::Color = hex_color("rrggbb".as_bytes());
NAMED_COLOR_RE = re.compile(r'pub const (\w+): raylib_sys::Color = hex_color\("([0-9a-fA-F]{6})"')

# key = rrggbb  (optionally followed by an inline comment)
HEX_VALUE_RE = re.compile(
    r"^(?P<prefix>\s*[^#;=\s][^=]*=\s*)(?P<hex>[0-9a-fA-F]{6})\s*(?P<suffix>[#;].*)?$"
)


def load_palette():
    """Return an ordered list of (name, (r, g, b)) from the Rust palette."""
    text = PALETTE_SOURCE.read_text(encoding="utf-8")
    palette = []
    seen = set()
    for match in NAMED_COLOR_RE.finditer(text):
        name = match.group(1)
        if name in seen or name in CHARACTER_COLORS:
            continue
        seen.add(name)
        hexstr = match.group(2)
        palette.append((name, (int(hexstr[0:2], 16), int(hexstr[2:4], 16), int(hexstr[4:6], 16))))
    if not palette:
        raise SystemExit(f"No named colours found in {PALETTE_SOURCE}")
    return palette


def apply_lerp(c0, c1, t):
    """Mirror lerp_color_rgba in main.rs (truncating u8 cast)."""
    return tuple(int((1.0 - t) * a + t * b) for a, b in zip(c0, c1))


def dist2(a, b):
    return sum((x - y) ** 2 for x, y in zip(a, b))


def dot(a, b):
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def sub(a, b):
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])


def rounded_ts(t, precision=3):
    """The rounded t we will print, closest first, so ties prefer the true optimum."""
    scale = 10 ** precision
    base = round(t * scale) / scale
    candidates = []
    for offset in (0, -1, 1, -2, 2):
        c = round((base + offset / scale) * scale) / scale
        if 0.0 <= c <= 1.0 and c not in candidates:
            candidates.append(c)
    candidates.sort(key=lambda c: (abs(c - t), len(str(c))))
    return candidates


def best_two_color(target, palette):
    """Closest lerp(A, B, t) where A and B are distinct named colours."""
    best = None  # (dist2, name_a, name_b, t, rgb)
    for i in range(len(palette)):
        name_a, col_a = palette[i]
        for j in range(i + 1, len(palette)):
            name_b, col_b = palette[j]
            delta = sub(col_b, col_a)
            denom = dot(delta, delta)
            if denom == 0:
                continue
            t = dot(sub(target, col_a), delta) / denom
            t = min(1.0, max(0.0, t))
            for candidate in rounded_ts(t):
                rgb = apply_lerp(col_a, col_b, candidate)
                d = dist2(rgb, target)
                if best is None or d < best[0]:
                    best = (d, name_a, name_b, candidate, rgb)
    return best


def closest_point_on_triangle(p, a, b, c):
    """Return (closest_point, (alpha, beta, gamma)) for point p and triangle abc."""
    ab = sub(b, a)
    ac = sub(c, a)
    ap = sub(p, a)
    d1 = dot(ab, ap)
    d2 = dot(ac, ap)
    if d1 <= 0.0 and d2 <= 0.0:
        return a, (1.0, 0.0, 0.0)

    bp = sub(p, b)
    d3 = dot(ab, bp)
    d4 = dot(ac, bp)
    if d3 >= 0.0 and d4 <= d3:
        return b, (0.0, 1.0, 0.0)

    vc = d1 * d4 - d3 * d2
    if vc <= 0.0 and d1 >= 0.0 and d3 <= 0.0:
        v = d1 / (d1 - d3)
        return tuple(a[i] + v * ab[i] for i in range(3)), (1.0 - v, v, 0.0)

    cp = sub(p, c)
    d5 = dot(ab, cp)
    d6 = dot(ac, cp)
    if d6 >= 0.0 and d5 <= d6:
        return c, (0.0, 0.0, 1.0)

    vb = d5 * d2 - d1 * d6
    if vb <= 0.0 and d2 >= 0.0 and d6 <= 0.0:
        w = d2 / (d2 - d6)
        return tuple(a[i] + w * ac[i] for i in range(3)), (1.0 - w, 0.0, w)

    va = d3 * d6 - d5 * d4
    if va <= 0.0 and (d4 - d3) >= 0.0 and (d5 - d6) >= 0.0:
        w = (d4 - d3) / ((d4 - d3) + (d5 - d6))
        return tuple(b[i] + w * (c[i] - b[i]) for i in range(3)), (0.0, 1.0 - w, w)

    denom = 1.0 / (va + vb + vc)
    v = vb * denom
    w = vc * denom
    return (
        tuple(a[i] + ab[i] * v + ac[i] * w for i in range(3)),
        (1.0 - v - w, v, w),
    )


def best_three_color(target, palette):
    """Closest nested lerp(lerp(A, B, t1), C, t2) via barycentric projection."""
    best = None  # (dist2, name_a, name_b, name_c, t1, t2)
    for i in range(len(palette)):
        name_a, col_a = palette[i]
        for j in range(i + 1, len(palette)):
            name_b, col_b = palette[j]
            for k in range(len(palette)):
                if k == i or k == j:
                    continue
                name_c, col_c = palette[k]
                point, bary = closest_point_on_triangle(target, col_a, col_b, col_c)
                alpha, beta, gamma = bary
                t2 = gamma
                t1 = 0.0 if (alpha + beta) <= 1e-9 else beta / (alpha + beta)
                d = dist2(point, target)
                if best is None or d < best[0]:
                    best = (d, name_a, name_b, name_c, t1, t2)

    if best is None:
        return None

    # Score what the game will compute with the rounded t values.
    _, name_a, name_b, name_c, t1, t2 = best
    colors = dict(palette)
    best = None
    for c1 in rounded_ts(t1):
        for c2 in rounded_ts(t2):
            rgb = apply_lerp(apply_lerp(colors[name_a], colors[name_b], c1), colors[name_c], c2)
            d = dist2(rgb, target)
            if best is None or d < best[0]:
                best = (d, name_a, name_b, name_c, c1, c2, rgb)
    return best


def fmt_t(t):
    return f"{round(t, 3):g}"


def approximate(target, palette, colors, tolerance):
    """Return (expression, resulting_rgb, distance) using the requested mode."""
    for name, col in palette:
        if col == target:
            return name, col, 0.0

    d2, name_a, name_b, t, rgb = best_two_color(target, palette)
    two_dist = d2 ** 0.5
    if t == 0.0:
        two = (name_a, rgb, two_dist)
    elif t == 1.0:
        two = (name_b, rgb, two_dist)
    else:
        two = (f"lerp({name_a}, {name_b}, {fmt_t(t)})", rgb, two_dist)
    if colors == "2" or (colors == "auto" and two_dist <= tolerance):
        return two

    three = best_three_color(target, palette)
    if three is None or three[0] >= d2:
        return two

    three_d2, ta, tb, tc, t1, t2, three_rgb = three
    if t2 == 0.0:
        expr = f"lerp({ta}, {tb}, {fmt_t(t1)})"
    elif t1 == 0.0:
        expr = f"lerp({ta}, {tc}, {fmt_t(t2)})"
    elif t1 == 1.0:
        expr = f"lerp({tb}, {tc}, {fmt_t(t2)})"
    else:
        expr = f"lerp(lerp({ta}, {tb}, {fmt_t(t1)}), {tc}, {fmt_t(t2)})"
    return expr, three_rgb, three_d2 ** 0.5


def process_file(path, palette, args, report):
    text = path.read_bytes().decode("utf-8")
    lines = text.splitlines(keepends=True)
    out = []
    changed = 0
    for line in lines:
        body = line.rstrip("\r\n")
        ending = line[len(body):]
        stripped = body.lstrip()
        if stripped.startswith("#") or stripped.startswith(";"):
            out.append(line)
            continue
        match = HEX_VALUE_RE.match(body)
        if not match:
            out.append(line)
            continue
        target = tuple(int(match.group("hex")[i : i + 2], 16) for i in (0, 2, 4))
        value, rgb, distance = approximate(target, palette, args.colors, args.tolerance)
        report.append((distance, path, match.group("prefix").strip(), match.group("hex"), value, rgb))

        new_body = f"{match.group('prefix')}{value}"
        if match.group("suffix"):
            new_body += " " + match.group("suffix").lstrip()
        out.append(new_body + ending)
        changed += 1

    if not args.dry_run and changed:
        path.write_bytes("".join(out).encode("utf-8"))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("hex", nargs="?", help="just print the closest blend of this colour")
    parser.add_argument("--colors", choices=["2", "3", "auto"], default="auto")
    parser.add_argument("--tolerance", type=float, default=8.0, help="auto: use two colours within this distance")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    palette = load_palette()

    if args.hex:
        h = args.hex.lstrip("#")
        target = tuple(int(h[i : i + 2], 16) for i in (0, 2, 4))
        value, rgb, distance = approximate(target, palette, args.colors, args.tolerance)
        print(f"{h} -> {value}  (gives {''.join(f'{c:02x}' for c in rgb)}, distance {distance:.1f})")
        return

    report = []
    for path in sorted(REPO_ROOT.glob(CONFIG_GLOB)):
        process_file(path, palette, args, report)

    for distance, path, key, hexstr, value, rgb in report:
        print(f"{path.name:16s} {key:24s} {hexstr} -> {value:44s} gives {''.join(f'{c:02x}' for c in rgb)}  distance {distance:5.1f}")
    print(f"{len(report)} colours{' (dry run)' if args.dry_run else ''}")


if __name__ == "__main__":
    main()
