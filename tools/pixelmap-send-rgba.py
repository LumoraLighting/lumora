#!/usr/bin/env python3
"""Send operator-provided raw RGBA frames (or synthetic test pattern) to Lumora.

Loopback only. No media downloading, audio, DMX or automatic receiver/arm.
"""
import argparse
import getpass
import os
from pathlib import Path
import secrets
import socket
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from plugins.pixelmap.media_ingest import MAX_SIDE, encode_frame, capability


def read_exact(stream, size):
    chunks = bytearray()
    while len(chunks) < size:
        part = stream.read(size - len(chunks))
        if not part:
            if chunks:
                raise ValueError("input ended with an incomplete RGBA frame")
            return None
        chunks.extend(part)
    return bytes(chunks)


def pattern(w, h, sequence):
    # Authored numeric pattern, not a downloaded video. Alpha is opaque.
    return bytes(v for y in range(h) for x in range(w)
                 for v in ((x*255//max(1,w-1)+sequence*3)%256,
                           y*255//max(1,h-1), (sequence*7)%256, 255))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=9463)
    parser.add_argument("--width", type=int, default=256)
    parser.add_argument("--height", type=int, default=144)
    parser.add_argument("--fps", type=float, default=25)
    parser.add_argument("--test-pattern", action="store_true", help="generate a local synthetic RGB test pattern instead of reading stdin")
    parser.add_argument("--frames", type=int, default=0, help="stop after this many complete frames; zero means until EOF/interrupt")
    args = parser.parse_args()
    if (not 1024 <= args.port <= 65535 or not 1 <= args.width <= MAX_SIDE or not 1 <= args.height <= MAX_SIDE
            or not 1 <= args.fps <= 30 or not 0 <= args.frames <= 2**31-1):
        parser.error("port 1024–65535, dimensions 1–256, fps 1–30, frames nonnegative")
    token = os.environ.get("LUMORA_MEDIA_TOKEN") or getpass.getpass("Current Lumora native media token: ")
    capability(token)
    publisher = secrets.token_hex(16)
    try:
        with socket.create_connection(("127.0.0.1", args.port), timeout=.5) as conn:
            seq = 0
            while not args.frames or seq < args.frames:
                start = time.monotonic()
                raw = (pattern(args.width,args.height,seq) if args.test_pattern else
                       read_exact(sys.stdin.buffer,args.width*args.height*4))
                if raw is None:
                    break
                conn.sendall(encode_frame(token,publisher,seq,(args.width,args.height,raw)))
                seq += 1
                # Never catch up by sending a burst after an upstream stall.
                time.sleep(max(0,1/args.fps-(time.monotonic()-start)))
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    try:
        main()
    except (OSError,ValueError) as error:
        raise SystemExit(str(error)) from None
