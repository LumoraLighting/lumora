"""Shared vectors for lumora.fade (picked up by tools/gen_vectors.py)."""
from lumora.fade import CURVES, Fade, fade_value

ERRORS = (ValueError, KeyError, TypeError, AttributeError)
BIG = 2 ** 62


def attempt(fn):
    try:
        return {"ok": fn()}
    except ERRORS:
        return {"error": True}


def vectors():
    cases = []

    def add(*args):
        cases.append({"args": list(args), **attempt(lambda: fade_value(*args))})

    for curve in CURVES:
        for start, end in ((0, 65535), (65535, 0), (100, 101), (7, 7), (40000, 1000)):
            for up, down in ((7, 9), (1000000, 3000000)):
                for elapsed, delay in ((-1, 0), (0, 0), (1, 0), (3, 1), (5, 2),
                                       (500000, 0), (1500000, 500000),
                                       (2999999, 0), (3000000, 0)):
                    add(start, end, elapsed, delay, up, down, curve)
    # Exact half rounding on both rising and falling fades.
    for curve in CURVES:
        for x in range(0, 9):
            add(0, 1, x, 0, 8, 8, curve)
            add(1, 0, x, 0, 8, 8, curve)
            add(0, 3, x, 0, 8, 8, curve)
            add(3, 0, x, 0, 8, 8, curve)
    # Zero durations snap; asymmetric up/down.
    add(0, 100, 0, 0, 0, 5, "linear")
    add(100, 0, 0, 0, 5, 0, "linear")
    add(100, 0, 2, 0, 5, 10, "linear")
    add(0, 100, 2, 0, 5, 10, "linear")
    # Long durations must not overflow (exercise > 64 bit intermediates).
    for curve in CURVES:
        for elapsed in (1, BIG // 3, BIG // 2 - 1, BIG // 2, BIG // 2 + 1, BIG - 1, BIG,
                        2 ** 63 - 1):
            for start, end in ((0, 65535), (65535, 0), (12345, 54321), (54321, 12345)):
                add(start, end, elapsed, 0, BIG, BIG, curve)
                add(start, end, elapsed, 5, 2 ** 63 - 1, 2 ** 63 - 1, curve)
    add(0, 65535, 2 ** 63 - 1, 2 ** 63 - 1, 2 ** 63 - 1, 2 ** 63 - 1, "linear")
    add(0, 65535, 2 ** 63 - 1, 0, 2 ** 63 - 1, 2 ** 63 - 1, "ease-in-out")
    add(0, 65535, 0, 0, 2 ** 63 - 1, 2 ** 63 - 1, "ease-out")
    add(0, 65535, -(2 ** 63), 0, 10, 10, "linear")
    add(0, 65535, 2 ** 63 - 1, 2 ** 63 - 1, 10, 10, "linear")
    # Rejected input.
    add(-1, 5, 0, 0, 0, 0, "linear")
    add(0, 65536, 0, 0, 0, 0, "linear")
    add(0, 5, 0, -1, 0, 0, "linear")
    add(0, 5, 0, 0, -1, 0, "linear")
    add(0, 5, 0, 0, 0, -1, "linear")
    add(0, 5, 0, 0, 1, 1, "bounce")
    add(0, 5, 0, 0, 1, 1, "")
    add(0, 5, 0, 0, 1, 1, None)
    add(0, 5, 0, 0, 1, 1, "LINEAR")
    add(True, 5, 0, 0, 1, 1, "linear")
    add(0, 5, False, 0, 1, 1, "linear")
    add(0.0, 5, 0, 0, 1, 1, "linear")
    add(0, 5, 0.5, 0, 1, 1, "linear")
    add(0, 5, 0, 0, 1.0, 1, "linear")
    add(0, "5", 0, 0, 1, 1, "linear")
    add(0, None, 0, 0, 1, 1, "linear")

    fades = []
    specs = [
        ((0, 1000, 100, 0, 1000, 1000, "linear"), [50, 100, 600, 1100, 5000]),
        ((1000, 0, 0, 10, 100, 200, "ease-in"), [0, 5, 10, 60, 210, 400]),
        ((0, 65535, -50, 0, BIG, BIG, "ease-in-out"), [-50, 0, BIG // 2, BIG]),
        ((0, 10, 0, 0, 0, 0, "snap"), [-1, 0, 1]),
        ((-1, 10, 0, 0, 0, 0, "snap"), []),
        ((0, 10, 0, 0, 0, 0, "wobble"), []),
        ((0, 10, 0.5, 0, 0, 0, "snap"), []),
    ]
    for spec, times in specs:
        def run(spec=spec, times=times):
            f = Fade(*spec)
            return [f.value_at(t) for t in times]
        fades.append({"fade": list(spec), "times": times, **attempt(run)})

    retargets = []
    rspecs = [
        ((0, 1000, 0, 0, 1000, 1000, "linear"), (400, 0, 0, 100, 100, "linear"),
         [400, 450, 500, 1000]),
        ((0, 1000, 0, 100, 1000, 1000, "ease-in"), (50, 500, 0, 0, 0, "linear"),
         [50, 51]),
        ((1000, 0, 0, 0, 1000, 1000, "ease-out"), (999, 20, 0, 10, 10, "ease-in-out"),
         [999, 1004, 1009, 1100]),
        ((0, 65535, 0, 0, BIG, BIG, "linear"), (BIG // 2, 0, 0, BIG, BIG, "ease-in-out"),
         [0, BIG // 2, BIG]),
        ((0, 10, 0, 0, 10, 10, "linear"), (5, 70000, 0, 0, 0, "linear"), [5]),
        ((0, 10, 0, 0, 10, 10, "linear"), (5, 7, -1, 0, 0, "linear"), [5]),
        ((0, 10, 0, 0, 10, 10, "linear"), (5, 7, 0, 0, 0, "nope"), [5]),
        ((0, 10, 0, 0, 10, 10, "linear"), (5.5, 7, 0, 0, 0, "linear"), [5]),
    ]
    for spec, rt, times in rspecs:
        def run(spec=spec, rt=rt, times=times):
            g = Fade(*spec).retarget(*rt)
            return [g.value_at(rt[0] + t) for t in times]
        retargets.append({"fade": list(spec), "retarget": list(rt), "times": times,
                          **attempt(run)})
    return {"values": cases, "fades": fades, "retargets": retargets}
