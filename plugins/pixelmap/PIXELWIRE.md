# Indexed pixel frames (LPX1)

The pixel plugin sends its v40 hello. Only an authenticated Values welcome
with `pixelwire: "LPX1"` enables binary records (engine wire 44). Otherwise
use JSON Set/SetBatch. Only the coordinator connects to the engine.

Send a newline-terminated JSON SetBatch line with either `PixelMap`
(fields `bytes` and `epoch`, an array of 16 random bytes for this mapping)
or `PixelFrame` (field `bytes`). Immediately follow it with exactly that
many raw bytes, without a trailing newline. PixelMap carries the UTF-8 JSON
array of key pairs (at most 2 MiB), PixelFrame carries one frame below.
Each body has a two-second deadline. Wait for Done before advancing.
Static looks have no idle deadline between records.

A dictionary for one mapping has at most 16,384 unique, lexicographically sorted
(fixture, attribute) pairs; each UTF-8 component is 1–256 bytes. Its SHA-256 digest
hashes each component as a big-endian u16 length followed by UTF-8 bytes.
The 65-byte big-endian header is magic LPX1, u8 kind, 16-byte connection epoch,
32-byte dictionary digest, u64 contiguous sequence, u16 set count, u16 gone count.

* FULL (1): exactly one u16 value per slot in dictionary order.
* DELTA (2): ordered unique (u16 slot, u16 value) rows followed by ordered u16
  release slots, with no overlap. Release slots must be currently owned.
* RELEASE (3): no payload; clears all connection-owned values and terminates
  this epoch. A fresh epoch is necessary to resume. Disconnect likewise clears.
* Maximum frame is 65 + 4 × 16,384 bytes. Length, bounds, epoch, digest and sequence
  are validated before the candidate ownership map is published.
  Invalid or incomplete bodies disconnect and release. Address edits keep
  stable fixture keys. A changed rig can release and register again on the
  same connection. The engine validates new values against its current patch.

## Measurement

GitHub #518 head 6a411e076c33b7e737f49690f018d74299759a1e:
[release performance action](https://github.com/LumoraLighting/lumora/actions/runs/52341200665).
30 samples after warm-up, synthetic 16,384 RGBW values. JSON preparation p50
unchanged 6.298 -> 0.221 ms; sparse 6.538 -> 1.492; dense 48.909 -> 17.975;
release 45.268 -> 16.335. In-process Rust dense Set p50 23.829 -> 24.100 ms,
sparse 1.748 -> 1.730 ms. Dense tick 0.229 -> 0.247 ms. Full release-build dry
atomic SetBatch acceptance passed; not evidence of 40 Hz multi-host rendering.
Full CI separately cancelled and rerun. Local cProfile on #518 shows sorting
and JSON encoding dominate the synthetic preparation path (12 samples per case,
instrumentation and shared host distort timing).

Run:
    python3 -m unittest discover -s tests -p test_pixelwire.py -v
    python3 tools/pixelwire-benchmark.py --frames 30
    python3 -m cProfile -s cumulative tools/pixelmap-wire-benchmark.py --frames 12

Local shared-host benchmark (15 samples, alternating encoders, no network):
case | JSON bytes | LPX1 bytes | JSON encode p50 ms | LPX1 encode p50 ms | LPX1 decode p50 ms
---|---:|---:|---:|---:|---:
unchanged | 32 | 65 | 0.901 | 17.822 | 0.445
256 changes | 10015 | 1089 | 8.899 | 19.236 | 0.668
dense | 666465 | 32833 | 77.884 | 28.100 | 5.412
release | 568161 | 65 | 70.435 | 5.393 | 0.618

Unchanged live frames are not sent at all. Sparse updates can cost
more CPU than JSON. These historical codec timings exclude transport and mixing.
