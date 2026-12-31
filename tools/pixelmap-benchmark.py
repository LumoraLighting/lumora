#!/usr/bin/env python3
"""Synthetic end-to-end render timings; no engine/network/DMX."""
import argparse
import base64
from array import array
from functools import partial
import math
from pathlib import Path
import statistics
import sys
import time
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from plugins.pixelmap.gpu import Worker
from plugins.pixelmap.pixelmap import make_plan, render


def loop(count, frames):
    """Seconds between the frames that the plugin's own main() sends.

    The engine and the workers are stand-ins that answer at once, so this is the
    plugin's work and its wait between frames, and nothing of a real rig.
    """
    from plugins.pixelmap import pixelmap as p, pixelwire
    pixels = tuple(p.Pixel(f"f{i//128}", i%128+1, (i/count,.5,.5),
                           tuple(f"{c}.{i%128+1}" for c in ("red","green","blue","white")),
                           False,1.,4.) for i in range(count))
    plan = p.Plan(pixels, (), renderer="distributed")
    workers = [{"address":f"127.0.0.{i+1}", "port":9470, "fingerprint":"0"*64, "token":"0"*64}
               for i in range(max(2, math.ceil(count/1024)))]
    sent, shown, asked = [], {}, []

    class Workers:
        last_ms, frame = 0, 0
        def configure(self, *args, **options):
            pass
        def compose(self, positions, linear, seconds, source):
            self.frame += 1
            return [((self.frame%127+1)/128,)*4] * len(positions)
        def status(self):
            return []
        def close(self):
            pass

    class Engine(p.Engine):
        def __init__(self):
            self.indexed, self.dictionary, self.blocks = True, None, None

        def say(self, value):
            if value == {"Ask":"Rig"}:
                return {"Rig":[]}
            if value == {"Ask":"Settings"}:
                asked.append(None)
                if len(asked) > 100 and not sent:
                    raise RuntimeError("the loop never sent a frame: " + str(shown.get("error")))
                settings = {"mapping":{"layers":[]}, "_session_arm":shown.get("arm")}
                if shown:
                    settings["_session_workers"] = {"token":shown["distributed"]["token"], "workers":workers}
                return {"Settings":settings}
            shown.update(value.get("Show", {}))

        def say_line(self, line):
            return "Done"

        def send_pixels(self, message, wanted, held):
            if len(wanted) != count*4:
                raise RuntimeError("partial RGBW frame")
            sent.append(time.perf_counter())
            if len(wanted) <= pixelwire.MAX_KEYS:
                super().send_pixels(message, wanted, held)
            else:
                # More than one atomic frame can hold: encoded in blocks only.
                if self.blocks is None:
                    keys, width = list(wanted), pixelwire.MAX_KEYS
                    self.blocks = [(pixelwire.Dictionary(keys[i:i+width]), {}) for i in range(0,len(keys),width)]
                for block, previous in self.blocks:
                    subset = {key:wanted[key] for key in block.keys}
                    pixelwire.encode(block, bytes(16), len(sent), subset, previous)
                    previous.update(subset)
                self.dictionary = True
            # Two frames of warm-up, then one more than the intervals wanted.
            if len(sent) == frames+3:
                raise KeyboardInterrupt

        def close(self):
            pass

    # The sizes above the live limit are let through here, to be measured only.
    with patch.object(p, "Engine", Engine), \
         patch.object(p, "Session", partial(p.Session, distributed_factory=Workers)), \
         patch.object(p, "make_plan", lambda *args, **options: plan), \
         patch.object(p.distributed, "MAX_PIXELS", max(count, p.distributed.MAX_PIXELS)), \
         patch.object(p.distributed, "MAX_WORKERS", max(len(workers), p.distributed.MAX_WORKERS)), \
         patch.object(p, "MAX_BATCH_ROWS", 10**6), patch.object(p, "MAX_LOGICAL_BYTES", 10**8), \
         patch.object(p, "MAX_BATCH_BYTES", 10**8):
        p.main()
    return [after-before for before, after in zip(sent[2:], sent[3:])]


def scale(frames, counts=(1024, 4096, 16384)):
    """Time the dense host path after workers reply, without raising live limits."""
    from plugins.pixelmap import pixelmap as p, pixelwire

    class Replies:
        def compose(self, positions, linear, seconds, source):
            return [source] * len(positions)

    for count in counts:
        pixels = tuple(p.Pixel(f"f{i//128}", i%128+1, (i/count,.5,.5),
                               tuple(f"{c}.{i%128+1}" for c in ("red","green","blue","white")),
                               False,1.,4.) for i in range(count))
        plan = p.Plan(pixels, (), renderer="distributed")
        cache, replies = p.RenderDeltaCache(), Replies()
        timings = {"convert": [], "encode": [], "total": []}
        # Above the LPX1 dictionary limit, measure independent codec blocks
        # only. They are never sent or presented as one atomic transaction.
        width = pixelwire.MAX_KEYS // 4
        blocks = [pixelwire.Dictionary((px.unit,c) for px in pixels[i:i+width]
                                       for c in px.channels)
                  for i in range(0,count,width)]
        previous = [{} for _ in blocks]
        for frame in range(frames+2):
            colour = ((frame%127+1)/128,)*4
            start = time.perf_counter()
            values, _ = render(plan, frame/30, colour, coordinator=replies, cache=cache)
            middle = time.perf_counter()
            if len(values) != count*4:
                raise RuntimeError("partial RGBW frame")
            for i, block in enumerate(blocks):
                subset = values if len(blocks)==1 else {k:values[k] for k in block.keys}
                pixelwire.encode(block, bytes(16), frame+1, subset, previous[i])
                previous[i] = subset
            end = time.perf_counter()
            if frame >= 2:
                for key, elapsed in zip(timings, (middle-start,end-middle,end-start)):
                    timings[key].append(elapsed*1000)
        print(f"{count} dense RGBW, {len(blocks)} codec block(s), host only, no worker or engine latency")
        for key, samples in timings.items():
            print(f"  {key} median {statistics.median(samples):.2f} ms "
                  f"p95 {sorted(samples)[math.ceil(.95*frames)-1]:.2f} ms")
        part = max(("convert", "encode"), key=lambda key: statistics.median(timings[key]))
        print(f"  {part} takes the most time of the work, which leaves out the loop's wait")
        periods = sorted(1000*period for period in loop(count, frames))
        median, slow = statistics.median(periods), periods[math.ceil(.95*frames)-1]
        print(f"  plugin loop with its wait, stand-in engine and workers: median {median:.2f} ms "
              f"a frame, p95 {slow:.2f} ms, {1000/median:.1f} frames/s")
        print(f"  {'reaches' if median <= 1000/30 else 'does not reach'} 30 frames/s; "
              "a real engine and real workers only add time")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gpu", action="store_true", help="explicitly test the optional GPU worker too")
    parser.add_argument("--frames", type=int, default=120)
    parser.add_argument("--pixels", type=int, choices=(512,1024), default=512)
    parser.add_argument("--media", action="store_true", help="mix static raster and changing RGBA source layers")
    parser.add_argument("--media-side", type=int, choices=(16,256), default=16)
    parser.add_argument("--scale", action="store_true", help="measure dense distributed host costs")
    args = parser.parse_args()
    if not 10 <= args.frames <= 1000:
        parser.error("frames must be 10–1000")
    if args.scale:
        return scale(args.frames)
    n = args.pixels
    rig = [{"id":"bench", "number":1, "kind":"RGBW", "attributes":[
        f"{name}.{i}" for i in range(1,n+1) for name in ("red","green","blue","white")]}]
    layers = [{"kind":"gradient", "axis":"x", "a":[.2,.7,.1,.1], "b":[.6,.1,.3,.2]},
              {"kind":"checker", "scale":5, "a":[.1,.2,.3,.2], "b":[.7,.3,.1,0], "blend":"max", "opacity":.4},
              {"kind":"band", "speed":.2, "a":[.8,.2,.4,.1], "b":[.1,.3,.5,.1], "blend":"add", "opacity":.3},
              {"kind":"gradient", "axis":"y", "a":[.3,.5,.1,.3], "b":[.4,.1,.5,.1], "blend":"multiply", "opacity":.4}]*4
    sources = [None] * args.frames
    if args.media:
        image = bytes((i*37+11)%256 for i in range(8*8*4))
        raster = {"kind":"raster", "raster":{"width":8,"height":8,"rgba":base64.b64encode(image).decode()},
                  "opacity":.7,"blend":"over"}
        for i in range(0,len(layers),4):
            layers[i] = raster
            layers[i+2] = {"kind":"stream","opacity":.45,"blend":"add"}
        side = args.media_side
        # Repeated synthetic 256-byte pattern; generate at most 16 distinct
        # frames, retain bounded memory even for a long benchmark.
        patterns = [bytes((j*13+i*7)%256 for j in range(256)) * (side*side*4//256) for i in range(16)]
        sources = [(side,side,patterns[i%len(patterns)]) for i in range(args.frames)]
    plan = make_plan({"strips":[{"targets":[{"id":"bench","first":1,"count":n}],"columns":32}],
                      "layers":layers}, rig)
    print(f"{n} synthetic pixels × {len(layers)} layers, {args.frames} frames; {('mixed media '+str(args.media_side)+'x'+str(args.media_side)) if args.media else 'procedural'}; render + encoding (no transport)")
    expected, cpu_times = [], []
    keys = None
    for i, source in enumerate(sources):
        start = time.perf_counter()
        values, _ = render(plan, i*.025, source)
        cpu_times.append((time.perf_counter()-start)*1000)
        if args.gpu:
            if keys is None:
                keys = tuple(values)
            if tuple(values) != keys:
                raise RuntimeError("CPU changed destination keys")
            expected.append(array("H", values.values()))
    def describe(label, timings):
        print(f"{label}: median {statistics.median(timings):.2f} ms; p95 {sorted(timings)[math.ceil(len(timings)*.95)-1]:.2f} ms")
    describe("CPU", cpu_times)
    if args.gpu:
        worker = Worker(setup_timeout=15., frame_timeout=3.)  # benchmark only; no live timing assertion
        try:
            worker.configure(plan.layers, len(plan.pixels))
            render(plan, 0, sources[0], compositor=worker)  # warm up compilation/dispatch
            timings, max_error = [], 0
            for i, reference in enumerate(expected):
                start = time.perf_counter()
                values, _ = render(plan, i*.025, sources[i], compositor=worker)
                timings.append((time.perf_counter()-start)*1000)
                if tuple(values) != keys:
                    raise RuntimeError("GPU changed destination keys")
                max_error = max(max_error, max(abs(a-b) for a,b in zip(values.values(), reference)))
            describe("GPU (including host, dispatch and readback)", timings)
            print(f"Maximum CPU/GPU value difference: {max_error} / 65535")
            if max_error > 2:
                raise RuntimeError("GPU exceeds synthetic benchmark tolerance")
        finally:
            worker.close()


if __name__ == "__main__":
    main()
