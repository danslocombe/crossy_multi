"""Rollback feel sweep: how often a player would see a correction, by one-way delay.

Runs rollback_harness scenarios at a range of delays and averages, per peer per minute of play: the corrections
seen (a rollback changed a player on screen), other players moved by one (a hop shown late, partway through), the
peer's own player moved by one (pushed by someone it didn't know had moved), deaths that appeared, deaths undone,
round ends undone (a winner announcement shown from the predicted state, then taken back) and updates stalled (waiting for inputs past the prediction limit).

    python scripts/rollback_sweep.py [--seconds 120] [--seeds 3] [--delays 0,15,30,45,60,80,100,150]

Build the harness first: cargo build --manifest-path rollback_harness/Cargo.toml
"""

import argparse
import os
import re
import subprocess
import sys

REPO = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
EXE = os.path.join(REPO, "rollback_harness", "target", "debug", "rollback_harness" + (".exe" if os.name == "nt" else ""))

# The games: name and harness keys.
GAMES = [
    ("bots", ["peers=2", "inputs=bots"]),
    ("crowd", ["peers=4", "inputs=random", "press_rate=0.12"]),
]

PEER_LINE = re.compile(r"peer \d+:.*?updates (\d+).*?rollbacks (\d+) \(mean ([0-9.]+).*?stalled (\d+), waited (\d+)")
SEEN_LINE = re.compile(r"seen corrections: (\d+) \(others moved (\d+), own moved (\d+), deaths (\d+), deaths undone (\d+), round ends undone (\d+)")


def run(game_keys, delay, seconds, seed):
    jitter = delay // 4
    args = [EXE, "run", "name=sweep", "seconds=%d" % seconds, "delay_ms=%d" % delay, "jitter_ms=%d" % jitter,
            "loss=0.01", "duplicate=0", "net_seed=%d" % seed, "map_seed=%d" % (seed * 7919), "min_progress=0.1"] + game_keys
    out = subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True).stdout
    if not out.startswith("PASS"):
        print(out)
        raise SystemExit("harness run failed: %s" % " ".join(args))

    totals = [0] * 10  # minutes, seen, others, own, deaths, undone, stalled, rollbacks, frames rolled back, round ends undone
    peer = None
    for line in out.splitlines():
        m = PEER_LINE.search(line)
        if m:
            rollbacks = int(m.group(2))
            peer = (int(m.group(1)), int(m.group(4)), rollbacks, rollbacks * float(m.group(3)))
            continue
        m = SEEN_LINE.search(line)
        if m and peer:
            updates, stalled, rollbacks, rolled_back = peer
            totals[0] += updates / 3600.0
            for i in range(5):
                totals[1 + i] += int(m.group(1 + i))
            totals[6] += stalled
            totals[7] += rollbacks
            totals[8] += rolled_back
            totals[9] += int(m.group(6))
    return totals


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--seconds", type=int, default=120)
    parser.add_argument("--seeds", type=int, default=3)
    parser.add_argument("--delays", default="0,15,30,45,60,80,100,150")
    args = parser.parse_args()

    if not os.path.exists(EXE):
        raise SystemExit("No harness at %s: cargo build --manifest-path rollback_harness/Cargo.toml" % EXE)

    delays = [int(d) for d in args.delays.split(",")]
    print("Per peer per minute, %ds runs x %d seeds, jitter = delay / 4, 1%% loss." % (args.seconds, args.seeds))
    for name, keys in GAMES:
        print()
        print("%s (%s)" % (name, " ".join(keys)))
        print("| one-way delay | frames late (mean rollback) | seen corrections | others moved | own moved | deaths appeared | deaths undone | round ends undone | stalled updates |")
        print("|---|---|---|---|---|---|---|---|---|")
        for delay in delays:
            totals = [0] * 10
            for seed in range(1, args.seeds + 1):
                t = run(keys, delay, args.seconds, seed)
                for i in range(10):
                    totals[i] += t[i]
            minutes = totals[0]
            row = [totals[i] / minutes for i in range(1, 7)]
            late = totals[8] / totals[7] if totals[7] > 0 else 0.0
            print("| %d ms | %.1f | %.1f | %.1f | %.2f | %.2f | %.2f | %.2f | %.0f |" % (delay, late, row[0], row[1], row[2], row[3], row[4], totals[9] / minutes, row[5]))
            sys.stdout.flush()


if __name__ == "__main__":
    main()
