#!/usr/bin/env python3
"""Compare offline indexed frames vs current JSON SetBatch (no network/DMX)."""
import argparse
import json
from pathlib import Path
import statistics
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from plugins.pixelmap import pixelmap as p, pixelwire as w


def json_frame(new, previous, seq):
    message = p.packet(new, previous)
    line = p.encode_record(message)
    return sum(len(b) for _, b in p.prepare_batch(message, seq)) if len(line) >= p.MAX_PACKET else len(line)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--frames", type=int, default=30)
    args = parser.parse_args()
    if not 1 <= args.frames <= 1000:
        parser.error("frames must be 1..1000")
    keys = [(f"synthetic-strip-{i+1:02}", f"{name}.{cell+1}")
            for i in range(32) for cell in range(128)
            for name in ("cyan", "magenta", "yellow", "white")]
    dictionary = w.Dictionary(keys)
    epoch = b"\0" * 16  # synthetic only, never a live connection epoch
    full = dict.fromkeys(keys, 12345)
    dense = dict.fromkeys(keys, 54321)
    sparse = {**full, **dict.fromkeys(keys[::64], 54321)}
    for name, new in (("unchanged", full.copy()), ("sparse", sparse),
                      ("dense", dense), ("release", {})):
        samples = {key: [] for key in ("json_encode", "binary_encode", "binary_decode")}
        for i in range(args.frames+3):
            receiver = w.Receiver(dictionary, epoch)
            receiver.apply(w.encode(dictionary, epoch, 1, full, {}))
            def measure_json():
                start = time.perf_counter_ns()
                size = json_frame(new, full, 2)
                return size, (time.perf_counter_ns()-start)/1e6
            def measure_binary():
                start = time.perf_counter_ns()
                frame = w.encode(dictionary, epoch, 2, new, full)
                return frame, (time.perf_counter_ns()-start)/1e6
            if i % 2:
                frame, binary_ms = measure_binary()
                json_bytes, json_ms = measure_json()
            else:
                json_bytes, json_ms = measure_json()
                frame, binary_ms = measure_binary()
            start = time.perf_counter_ns()
            receiver.apply(frame)
            decode_ms = (time.perf_counter_ns()-start)/1e6
            assert receiver.held == new
            if i >= 3:
                for key, value in zip(samples, (json_ms, binary_ms, decode_ms)):
                    samples[key].append(value)
        print(json.dumps({"case": name, "keys": len(keys), "json_bytes": json_bytes,
                          "binary_bytes": len(frame),
                          "p50_ms": {key: round(statistics.median(values), 3) for key, values in samples.items()},
                          "p95_ms": {key: round(sorted(values)[(95*len(values)+99)//100-1], 3)
                                     for key, values in samples.items()}}), flush=True)


if __name__ == "__main__":
    main()
