#!/usr/bin/env python3
"""Synthetic end-to-end render timings; no engine/network/DMX."""
import argparse
import math
from pathlib import Path
import statistics
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from plugins.pixelmap.gpu import Worker
from plugins.pixelmap.pixelmap import make_plan, render


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gpu", action="store_true", help="explicitly test the optional GPU worker too")
    parser.add_argument("--frames", type=int, default=120)
    args = parser.parse_args()
    if not 10 <= args.frames <= 1000:
        parser.error("frames must be 10–1000")
    n = 512
    rig = [{"id":"bench", "number":1, "kind":"RGBW", "attributes":[
        f"{name}.{i}" for i in range(1,n+1) for name in ("red","green","blue","white")]}]
    layers = [{"kind":"gradient", "axis":"x", "a":[.2,.7,.1,.1], "b":[.6,.1,.3,.2]},
              {"kind":"checker", "scale":5, "a":[.1,.2,.3,.2], "b":[.7,.3,.1,0], "blend":"max", "opacity":.4},
              {"kind":"band", "speed":.2, "a":[.8,.2,.4,.1], "b":[.1,.3,.5,.1], "blend":"add", "opacity":.3},
              {"kind":"gradient", "axis":"y", "a":[.3,.5,.1,.3], "b":[.4,.1,.5,.1], "blend":"multiply", "opacity":.4}]*4
    plan = make_plan({"strips":[{"targets":[{"id":"bench","first":1,"count":n}],"columns":32}],
                      "layers":layers}, rig)
    print(f"{n} synthetic pixels × {len(layers)} layers, {args.frames} frames; render + encoding (no transport)")
    expected = []
    for i in range(args.frames):
        start = time.perf_counter()
        values, _ = render(plan, i*.025)
        expected.append((values, (time.perf_counter()-start)*1000))
    def describe(label, timings):
        print(f"{label}: median {statistics.median(timings):.2f} ms; p95 {sorted(timings)[math.ceil(len(timings)*.95)-1]:.2f} ms")
    describe("CPU", [ms for _,ms in expected])
    if args.gpu:
        worker = Worker(setup_timeout=15., frame_timeout=3.)  # benchmark only; no live timing assertion
        try:
            worker.configure(plan.layers, len(plan.pixels))
            render(plan, 0, compositor=worker)  # warm up compilation/dispatch
            timings, max_error = [], 0
            for i, (reference, _) in enumerate(expected):
                start = time.perf_counter()
                values, _ = render(plan, i*.025, compositor=worker)
                timings.append((time.perf_counter()-start)*1000)
                if values.keys() != reference.keys():
                    raise RuntimeError("GPU changed destination keys")
                max_error = max(max_error, max(abs(values[k]-reference[k]) for k in values))
            describe("GPU (including host, dispatch and readback)", timings)
            print(f"Maximum CPU/GPU value difference: {max_error} / 65535")
            if max_error > 2:
                raise RuntimeError("GPU exceeds synthetic benchmark tolerance")
        finally:
            worker.close()


if __name__ == "__main__":
    main()
