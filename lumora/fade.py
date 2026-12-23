"""Deterministic fade calculation (reference behaviour, stdlib only).

Time is always an argument in integer microseconds; no clock is read.
Values are 16-bit integers (0..65535). All maths is exact integer maths.

Progress is the exact rational t = x/d, where x is the time elapsed since
the delay ended and d is the duration (up if end > start, otherwise down):
  linear       t
  ease-in      t^2
  ease-out     1 - (1 - t)^2
  ease-in-out  2t^2 for t < 1/2, else 1 - 2(1 - t)^2
  snap         0 before the end, 1 at and after the end
Rounding rule: the distance |end - start| * progress is rounded half up
(on the magnitude) to an integer and applied toward the end value, so
results are symmetric for rising and falling fades and never leave the
range between start and end. Zero duration is a snap.
"""

CURVES = ("linear", "ease-in", "ease-out", "ease-in-out", "snap")
MAX_VALUE = 0xFFFF


def _check_int(name, v, lo=None, hi=None):
    if type(v) is not int:
        raise TypeError("%s must be an int" % name)
    if lo is not None and v < lo or hi is not None and v > hi:
        raise ValueError("%s out of range" % name)


def _validate(start, end, delay_us, up_us, down_us, curve):
    _check_int("start", start, 0, MAX_VALUE)
    _check_int("end", end, 0, MAX_VALUE)
    _check_int("delay_us", delay_us, 0)
    _check_int("up_us", up_us, 0)
    _check_int("down_us", down_us, 0)
    if curve not in CURVES:
        raise ValueError("unknown curve: %r" % (curve,))


def fade_value(start, end, elapsed_us, delay_us=0, up_us=0, down_us=0, curve="linear"):
    """Return the 16-bit value at elapsed_us since the fade was triggered."""
    _validate(start, end, delay_us, up_us, down_us, curve)
    _check_int("elapsed_us", elapsed_us)
    x = elapsed_us - delay_us
    if x < 0 or start == end:
        return start
    d = up_us if end > start else down_us
    if d == 0 or x >= d:
        return end
    if curve == "snap":
        return start
    # progress = num/den, exact
    if curve == "linear":
        num, den = x, d
    elif curve == "ease-in":
        num, den = x * x, d * d
    elif curve == "ease-out":
        num, den = d * d - (d - x) ** 2, d * d
    else:
        if 2 * x < d:
            num, den = 2 * x * x, d * d
        else:
            num, den = d * d - 2 * (d - x) ** 2, d * d
    dist = abs(end - start)
    step = (2 * dist * num + den) // (2 * den)  # round half up
    return start + step if end > start else start - step


class Fade:
    """Immutable running fade; retarget() returns a new Fade, never mutates."""

    __slots__ = ("start", "end", "t0_us", "delay_us", "up_us", "down_us", "curve")

    def __init__(self, start, end, t0_us, delay_us=0, up_us=0, down_us=0, curve="linear"):
        _validate(start, end, delay_us, up_us, down_us, curve)
        _check_int("t0_us", t0_us)
        for n, v in (("start", start), ("end", end), ("t0_us", t0_us),
                     ("delay_us", delay_us), ("up_us", up_us),
                     ("down_us", down_us), ("curve", curve)):
            object.__setattr__(self, n, v)

    def __setattr__(self, name, value):
        raise AttributeError("Fade is immutable")

    def value_at(self, now_us):
        return fade_value(self.start, self.end, now_us - self.t0_us, self.delay_us,
                          self.up_us, self.down_us, self.curve)

    def retarget(self, now_us, new_end, delay_us=0, up_us=0, down_us=0, curve="linear"):
        """Start a new fade from the current value at now_us (no jump)."""
        _check_int("now_us", now_us)
        return Fade(self.value_at(now_us), new_end, now_us, delay_us, up_us, down_us, curve)
