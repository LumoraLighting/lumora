# Indexed pixel frame experiment (LPX1)

This is **offline research**, not a supported plugin protocol. The active v40 JSON
Set/SetBatch and authenticated TLS worker protocol are unchanged. Only the
coordinator owns plugin values; no worker has an engine or DMX output path.

A dictionary for one mapping has at most 16,384 unique, lexicographically sorted
(fixture, attribute) pairs; each UTF-8 component is 1–256 bytes. Its SHA-256 digest
hashes each component as a big-endian u16 length followed by UTF-8 bytes.
The 65-byte big-endian header is magic LPX1, u8 kind, 16-byte connection epoch,
32-byte dictionary digest, u64 contiguous sequence, u16 set count, u16 gone count.

* FULL (1): exactly one u16 value per slot in dictionary order.
* DELTA (2): ordered unique (u16 slot, u16 value) rows followed by ordered u16
  release slots, with no overlap. Release slots must be currently owned.
* RELEASE (3): no payload; clears all connection-owned values and terminates
  this offline epoch. A fresh epoch is necessary to resume. Disconnect likewise clears.
* Maximum frame is 65 + 4 × 16,384 bytes. Length, bounds, epoch, digest and sequence
  are validated before the candidate ownership map is published. This model
  does not parse a stream or provide authentication; malformed input leaves the
  old map untouched and a future transport must close/release on protocol error.

The receiver is a model, not an engine mixer. In a negotiated live implementation,
authenticate the existing Values connection, register keys only after rig/attribute
validation, invalidate dictionary on patch or mapping change, bind epoch to fresh
arm and connection, read bounded headers/bodies under an absolute deadline, apply
through a single validated mixer transaction, ACK before advancing sender state,
and close/release on any malformed, late or lost frame. Never apply shards or
automatically fall back to CPU on worker loss. Preserve cue/programmer priority,
overlapping plugin ownership, 16-bit exactness and all existing SetBatch bounds.
The current limit deliberately does not attempt 65k pixels; larger slot spaces
would need a new format and resource/latency tests.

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

Unchanged live frames are not sent at all. The binary prototype validates both
maps every call and is slower on sparse data: it is not ready for deployment.
The large dense/release payload reductions justify profiling a Rust-native,
prevalidated slot path; don't infer end-to-end speed from byte counts.
