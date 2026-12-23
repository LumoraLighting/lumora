"""Offline frame computation from a Patch. No network or DMX output."""
from lumora.patch import UNIVERSE_SIZE


def compute_frames(patch, values):
    """Return {universe: 512-byte frame} for every patched universe.

    `values` maps fixture ID -> sequence of 16-bit ints. Value k fills channels
    start+2k (coarse, high byte) and start+2k+1 (fine, low byte). Channels
    without a value are 0. Output does not depend on input order.
    """
    frames = {}
    patched = set()
    for fixture_id, universe, _, _ in patch.entries():
        patched.add(fixture_id)
        frames.setdefault(universe, bytearray(UNIVERSE_SIZE))
    for fixture_id in sorted(values, key=str):
        if fixture_id not in patched:
            raise ValueError("unknown fixture id: %r" % (fixture_id,))
        universe, address, channels = patch.get(fixture_id)
        seq = values[fixture_id]
        if isinstance(seq, (str, bytes, int)):
            raise ValueError("values must be a sequence of integers")
        seq = list(seq)
        if len(seq) > channels // 2:
            raise ValueError("too many values for fixture " + fixture_id)
        for v in seq:
            if type(v) is not int or not 0 <= v <= 65535:
                raise ValueError("value outside 0..65535")
        frame = frames[universe]
        for k, v in enumerate(seq):
            i = address - 1 + 2 * k
            frame[i], frame[i + 1] = v >> 8, v & 255
    return {u: bytes(f) for u, f in sorted(frames.items())}
