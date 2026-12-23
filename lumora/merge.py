"""Value merging: resolves 16-bit values per (fixture id, attribute).

Highest source priority wins. Among sources with equal priority the
attribute's mode decides: "htp" (highest), "ltp" (highest activation
counter, never the clock) or "lowest". Remaining ties go to the
lexicographically smallest source id. An active programmer value
overrides all playback. Every result carries its winning source.
"""

PROGRAMMER = "programmer"
MODES = ("htp", "ltp", "lowest")
MAX_VALUE = 65535


def _int(value, name):
    if type(value) is not int:
        raise ValueError(name + " must be an integer")
    return value


def _name(value, name):
    if not isinstance(value, str) or not value:
        raise ValueError(name + " must be a non-empty string")
    return value


def _level(value):
    if not 0 <= _int(value, "value") <= MAX_VALUE:
        raise ValueError("value must be 0..65535")
    return value


class Merger:
    def __init__(self):
        self._priority = {}    # source -> priority
        self._values = {}      # (fixture, attribute) -> {source: (value, activation)}
        self._modes = {}       # attribute -> mode
        self._programmer = {}  # (fixture, attribute) -> value

    def set_mode(self, attribute, mode):
        _name(attribute, "attribute")
        if mode not in MODES:
            raise ValueError("mode must be one of " + ", ".join(MODES))
        self._modes[attribute] = mode

    def add_source(self, source, priority):
        if _name(source, "source") == PROGRAMMER:
            raise ValueError("source id is reserved")
        _int(priority, "priority")
        self._priority[source] = priority

    def set_value(self, source, fixture, attribute, value, activation=0):
        if source not in self._priority:
            raise ValueError("unknown source")
        _name(fixture, "fixture id")
        _name(attribute, "attribute")
        _level(value)
        _int(activation, "activation")
        self._values.setdefault((fixture, attribute), {})[source] = (value, activation)

    def clear_value(self, source, fixture, attribute):
        sources = self._values.get((fixture, attribute), {})
        sources.pop(source, None)
        if not sources:
            self._values.pop((fixture, attribute), None)

    def set_programmer(self, fixture, attribute, value):
        _name(fixture, "fixture id")
        _name(attribute, "attribute")
        self._programmer[(fixture, attribute)] = _level(value)

    def clear_programmer(self, fixture=None, attribute=None):
        """Clear matching values. An omitted argument matches everything."""
        self._programmer = {
            (f, a): v for (f, a), v in self._programmer.items()
            if (fixture is not None and f != fixture)
            or (attribute is not None and a != attribute)}

    def resolve(self):
        """Return {(fixture, attribute): (value, winning source)}."""
        out = {}
        for key, sources in self._values.items():
            top = max(self._priority[s] for s in sources)
            cands = [(s, v, act) for s, (v, act) in sources.items()
                     if self._priority[s] == top]
            mode = self._modes.get(key[1], "htp")
            if mode == "htp":
                s, v, _ = min(cands, key=lambda c: (-c[1], c[0]))
            elif mode == "lowest":
                s, v, _ = min(cands, key=lambda c: (c[1], c[0]))
            else:
                s, v, _ = min(cands, key=lambda c: (-c[2], c[0]))
            out[key] = (v, s)
        for key, v in self._programmer.items():
            out[key] = (v, PROGRAMMER)
        return out
