#!/usr/bin/env python3
"""Synthetic local pixel frame preparation benchmark (no output/network).

Run from the checkout with Python 3.9+. Times include diff and batch record
preflight, not worker rendering, transport, engine mixing or fixture output.
"""
import argparse
import json
from pathlib import Path
import platform
import statistics
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from plugins.pixelmap import pixelmap as p


def percentile(samples, fraction):
    ordered = sorted(samples)
    return ordered[max(0, min(len(ordered)-1, int(len(ordered)*fraction + .999999)-1))]


def run(frames):
    keys = [(f"synthetic-strip-{i+1:02}", f"{name}.{cell+1}")
            for i in range(32) for cell in range(128)
            for name in ("cyan", "magenta", "yellow", "white")]
    full = dict.fromkeys(keys, 12345)
    changed = dict.fromkeys(keys, 54321)
    sparse = {**full, **dict.fromkeys(keys[::64], 54321)}
    for name, new, previous in (("unchanged", full, full.copy()), ("sparse", sparse, full),
                                ("dense", changed, full), ("release", {}, full)):
        samples = []
        for i in range(frames+3):
            start = time.perf_counter_ns()
            frame = p.packet(new, previous)
            # Match the live send path: reuse exact preflighted encoded lines.
            # The fallback lets the same benchmark run on the preceding revision.
            encoded = (json.dumps(frame, separators=(",", ":")) + "\n").encode()
            if len(encoded) >= p.MAX_PACKET:
                if hasattr(p, "prepare_batch"):
                    lines = [line for _, line in p.prepare_batch(frame, i+1)]
                else:
                    lines = [(json.dumps(r, separators=(",", ":")) + "\n").encode()
                             for r in p.batch_records(frame, i+1)]
            else:
                lines = [encoded]
            wire_bytes = sum(map(len, lines))
            elapsed = (time.perf_counter_ns()-start)/1e6
            if i >= 3:
                samples.append(elapsed)
        print(json.dumps({"case": name, "keys": len(keys), "frames": frames,
                          "rows": len(frame["Set"]["values"]), "gone": len(frame["Set"]["gone"]),
                          "records": len(lines), "wire_bytes": wire_bytes,
                          "p50_ms": round(statistics.median(samples), 3),
                          "p95_ms": round(percentile(samples, .95), 3),
                          "max_ms": round(max(samples), 3)}), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--frames", type=int, default=30)
    args = parser.parse_args()
    if not 1 <= args.frames <= 1000:
        parser.error("frames must be between 1 and 1000")
    print(json.dumps({"python": platform.python_version(), "platform": platform.platform()}))
    run(args.frames)
