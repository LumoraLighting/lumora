#!/usr/bin/env python3
"""Measure host post-processing after synthetic complete worker results."""
import argparse
import json
from pathlib import Path
import statistics
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from plugins.pixelmap import pixelmap as p


class Coordinator:
    def compose(self, *_):
        return self.rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--frames", type=int, default=30)
    args = parser.parse_args()
    if not 1 <= args.frames <= 1000:
        parser.error("frames must be 1..1000")
    pixels = tuple(p.Pixel(f"strip-{i//128}", i%128+1, ((i%128)/127, 0., 0.),
                          tuple(f"{name}.{i%128+1}" for name in ("red", "green", "blue", "white")),
                          False, 2.2, 1.) for i in range(4096))
    plan = p.Plan(pixels, (), renderer="distributed")
    worker = Coordinator()
    base = (.1, .2, .3, .4)
    for name, stride in (("unchanged", 0), ("sparse", 64), ("dense", 1)):
        cache = p.RenderDeltaCache()
        samples = {"uncached": [], "cached": []}
        for i in range(args.frames+3):
            colour = (.6, .2, .3, .4) if i%2 else base
            worker.rows = [colour if stride and j%stride == 0 else base for j in range(len(pixels))]
            results = {}
            order = ("cached", "uncached") if i%2 else ("uncached", "cached")
            for key in order:
                start = time.perf_counter_ns()
                results[key] = p.render(plan, i*.025, coordinator=worker,
                                        cache=cache if key == "cached" else None)
                elapsed = (time.perf_counter_ns()-start)/1e6
                if i >= 3:
                    samples[key].append(elapsed)
            if results["cached"] != results["uncached"]:
                raise AssertionError(f"{name} frame {i} differs from uncached output")
        print(json.dumps({"case":name, "pixels":len(pixels),
                          "p50_ms":{k:round(statistics.median(v),3) for k,v in samples.items()},
                          "p95_ms":{k:round(sorted(v)[(95*len(v)+99)//100-1],3) for k,v in samples.items()}}), flush=True)


if __name__ == "__main__":
    main()
