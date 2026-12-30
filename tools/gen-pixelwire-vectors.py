#!/usr/bin/env python3
"""Regenerate the cross-language LPX1 offline conformance fixture."""
import argparse
import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from plugins.pixelmap import pixelwire as w


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    keys = [("æ/ø", 'a"'), ("fixture", "red.1"), ("fixture", "blue.1"), ("fixture", "white.1")]
    dictionary = w.Dictionary(keys)
    epoch = bytes(range(16))
    full = dict(zip(dictionary.keys, [0, 65535, 1234, 32000]))
    sparse = dict(full)
    sparse[dictionary.keys[1]] = 42
    del sparse[dictionary.keys[2]]
    frames, previous = [], {}
    for i, new in enumerate([full, sparse, sparse, full, {}], 1):
        frames.append([w.encode(dictionary, epoch, i, new, previous).hex(),
                       [new.get(key) for key in dictionary.keys]])
        previous = new
    data = json.dumps(dict(keys=keys, digest=dictionary.digest.hex(), epoch=epoch.hex(),
                           frames=frames), ensure_ascii=False, indent=2) + "\n"
    target = ROOT / "vectors" / "pixelwire.json"
    if args.check:
        if target.read_text(encoding="utf-8") != data:
            raise SystemExit("LPX1 vector mismatch")
    else:
        target.write_text(data, encoding="utf-8")


if __name__ == "__main__":
    main()
