"""Cue list with tracking. Reference implementation of behaviour only.

Each cue stores only changed 16-bit values per (fixture id, attribute).
Values track forward until changed or released. A block cue stores the full
tracked state and stops earlier edits passing through.

A cue may have its own timing, {"up_us", "down_us", "delay_us", "curve"}, and a
follow time: how long after its start the next cue starts by itself. Instead of
a follow it may have a hang time: how long after the end of its fades the next
cue starts by itself, negative for before the end. Times are integer
microseconds. It may also have own times for some of its values, by the
name of an attribute or of a group of them such as "colour". What the names
cover is up to playback. This module only stores them. A cue may also have a name;
names need not be unique. A cue may set a tempo when it starts, in hundredths of
a beat per minute. One without a tempo leaves it as it is.

A cue may shift its values from unit to unit: the last of the "units" starts
"us" later than the first, in the order that "from" says. Shifts have names like
own times, or "all" for the whole cue. A cue with "mib" lets units that are dark
before it get ready for it (move in black). One with "assert" starts what goes on
from the cues before as if it set it itself. All are for playback to carry out.

A value may be linked to a named preset. The cue keeps the value itself, and
`update_links` rewrites it when the preset changes. Recording another value or
a release removes the link; copies made for cue-only and block cues keep it.

A cue may have parts, numbered 1 to 99, each with its own time and some of the
cue's changes, {(fixture id, attribute)}. A change is in one part at most, and
what takes it out of the cue takes it out of its part. An empty part stays until
it is removed. Nothing plays parts yet.
"""
import json
import re
from decimal import Decimal

from lumora.fade import CURVES

MAX_TIME_US = 86_400_000_000  # one day
MIN_TEMPO, MAX_TEMPO = 2000, 30000  # 20 to 300 beats per minute
ALL = "all"  # the name of a shift for the whole cue
MAX_PART = 99
DIRECTIONS = ("start", "reverse", "middle", "ends")
RELEASE = None  # stored change meaning "release this attribute"
_NUMBER = re.compile(r"[0-9]+(\.[0-9]+)?\Z")


def _text(value, name):
    if not isinstance(value, str) or not value:
        raise ValueError(name + " must be a non-empty string")
    return value


def _number(value):
    if not isinstance(value, str) or not _NUMBER.match(value):
        raise ValueError("cue number must be a string such as '1' or '1.5'")
    return Decimal(value)


def _value(value):
    if type(value) is not int or not 0 <= value <= 65535:
        raise ValueError("value must be an integer 0..65535")
    return value


def _time(value, name):
    if type(value) is not int or not 0 <= value <= MAX_TIME_US:
        raise ValueError(name + " must be an integer from 0 to one day")
    return value


def _hang(value):
    if type(value) is not int or not -MAX_TIME_US <= value <= MAX_TIME_US:
        raise ValueError("hang_us must be an integer from minus one day to one day")
    return value


def _tempo(value):
    if type(value) is not int or not MIN_TEMPO <= value <= MAX_TEMPO:
        raise ValueError("tempo must be an integer 2000..30000")
    return value


def _timing(value):
    """A checked copy. up_us and down_us are required; None means no timing."""
    if value is None:
        return None
    if not isinstance(value, dict):
        raise ValueError("timing must be an object")
    curve = value.get("curve", "linear")
    if curve not in CURVES:
        raise ValueError("unknown curve: %r" % (curve,))
    return {"up_us": _time(value["up_us"], "up_us"),
            "down_us": _time(value["down_us"], "down_us"),
            "delay_us": _time(value.get("delay_us", 0), "delay_us"),
            "curve": curve}


def _own_times(value):
    if value is None:
        return {}
    if not isinstance(value, dict):
        raise ValueError("times must be an object")
    times = {_text(name, "name"): _timing(timing) for name, timing in value.items()}
    return {name: timing for name, timing in times.items() if timing is not None}


def _shift(value):
    """A checked copy. None means no shift."""
    if value is None:
        return None
    if not isinstance(value, dict):
        raise ValueError("a shift must be an object")
    if value["from"] not in DIRECTIONS:
        raise ValueError("unknown direction: %r" % (value["from"],))
    if not isinstance(value["units"], list):
        raise ValueError("units must be a list")
    units = [_text(unit, "unit") for unit in value["units"]]
    if len(set(units)) != len(units):
        raise ValueError("duplicate unit in shift")
    return {"from": value["from"], "units": units, "us": _time(value["us"], "us")}


def _shifts(value):
    if value is None:
        return {}
    if not isinstance(value, dict):
        raise ValueError("shifts must be an object")
    shifts = {_text(name, "name"): _shift(shift) for name, shift in value.items()}
    return {name: shift for name, shift in shifts.items() if shift is not None}


def delays(shift):
    """{unit: how much later it starts}."""
    units, last = shift["units"], len(shift["units"]) - 1
    out = {}
    for i, unit in enumerate(units):
        odd = last % 2
        step, steps = {"start": (i, last), "reverse": (last - i, last)}.get(
            shift["from"], (abs(2 * i - last) - odd, last - odd))
        if shift["from"] == "ends":
            step = steps - step
        out[unit] = shift["us"] * step // steps if steps > 0 else 0
    return out


def _key(fixture, attribute):
    return (_text(fixture, "fixture id"), _text(attribute, "attribute"))


def _part(value):
    if type(value) is not int or not 1 <= value <= MAX_PART:
        raise ValueError("part number must be 1 to 99")
    return value


def _trim_parts(cue):
    """Take what is no longer a change of the cue out of its parts."""
    for part in cue["parts"].values():
        part["keys"] &= cue["changes"].keys()


class CueList:
    def __init__(self):
        self._cues = {}  # id -> {"number": str, "block": bool, "changes": {key: int|None},
        #       "timing": dict|None, "follow_us": int|None, "hang_us": int|None,
        #       "links": {key: preset name}, "name": str|None, "tempo": int|None,
        #       "times": {name: timing}, "shifts": {name: shift}, "mib": bool,
        #       "assert": bool, "parts": {number: {"time": timing, "keys": set}}}

    # -- structure ---------------------------------------------------------
    def _check_number(self, number, ignore_id=None):
        dec = _number(number)
        for cid, cue in self._cues.items():
            if cid != ignore_id and Decimal(cue["number"]) == dec:
                raise ValueError("duplicate cue number " + number)

    def order(self):
        """Cue IDs sorted numerically by cue number."""
        return sorted(self._cues, key=lambda c: Decimal(self._cues[c]["number"]))

    def number(self, cue_id):
        return self._cues[cue_id]["number"]

    def add_cue(self, cue_id, number, changes=None):
        """changes: {(fixture, attribute): value or RELEASE}."""
        _text(cue_id, "cue id")
        if cue_id in self._cues:
            raise ValueError("duplicate cue id " + cue_id)
        self._check_number(number)
        clean = {}
        for (fixture, attribute), value in (changes or {}).items():
            clean[_key(fixture, attribute)] = value if value is RELEASE else _value(value)
        self._cues[cue_id] = {"number": number, "block": False, "changes": clean,
                              "timing": None, "follow_us": None, "hang_us": None,
                              "links": {},
                              "name": None, "tempo": None, "times": {},
                              "shifts": {}, "mib": False, "assert": False, "parts": {}}

    def renumber(self, cue_id, number):
        self._cues[cue_id]  # KeyError if unknown
        self._check_number(number, ignore_id=cue_id)
        self._cues[cue_id]["number"] = number

    def timing(self, cue_id):
        """A copy of the cue's own timing, or None."""
        timing = self._cues[cue_id]["timing"]
        return None if timing is None else dict(timing)

    def set_timing(self, cue_id, timing):
        self._cues[cue_id]["timing"] = _timing(timing)

    def own_times(self, cue_id):
        """A copy of {name: timing}."""
        return {name: dict(t) for name, t in self._cues[cue_id]["times"].items()}

    def set_own_time(self, cue_id, name, timing):
        """None removes it, so that the timing of the cue applies."""
        times = self._cues[cue_id]["times"]
        name, timing = _text(name, "name"), _timing(timing)
        if timing is None:
            times.pop(name, None)
        else:
            times[name] = timing

    def shifts(self, cue_id):
        """A copy of {name: shift}."""
        shifts = self._cues[cue_id]["shifts"].items()
        return {name: dict(s, units=list(s["units"])) for name, s in shifts}

    def set_shift(self, cue_id, name, shift):
        """None removes it."""
        shifts = self._cues[cue_id]["shifts"]
        name, shift = _text(name, "name"), _shift(shift)
        if shift is None:
            shifts.pop(name, None)
        else:
            shifts[name] = shift

    def mib(self, cue_id):
        return self._cues[cue_id]["mib"]

    def set_mib(self, cue_id, on):
        if type(on) is not bool:
            raise ValueError("mib must be a boolean")
        self._cues[cue_id]["mib"] = on

    def asserts(self, cue_id):
        return self._cues[cue_id]["assert"]

    def set_assert(self, cue_id, on):
        if type(on) is not bool:
            raise ValueError("assert must be a boolean")
        self._cues[cue_id]["assert"] = on

    def follow_us(self, cue_id):
        return self._cues[cue_id]["follow_us"]

    def set_follow(self, cue_id, follow_us):
        """follow_us: time from this cue's start to the next cue's, or None.
        Setting one takes the hang away."""
        cue = self._cues[cue_id]
        cue["follow_us"] = None if follow_us is None else _time(follow_us, "follow_us")
        if follow_us is not None:
            cue["hang_us"] = None

    def hang_us(self, cue_id):
        return self._cues[cue_id]["hang_us"]

    def set_hang(self, cue_id, hang_us):
        """hang_us: time from the end of this cue's fades to the next cue's start,
        or None. Setting one takes the follow away."""
        cue = self._cues[cue_id]
        cue["hang_us"] = None if hang_us is None else _hang(hang_us)
        if hang_us is not None:
            cue["follow_us"] = None

    def name(self, cue_id):
        return self._cues[cue_id]["name"]

    def set_name(self, cue_id, name):
        """None removes the name."""
        self._cues[cue_id]["name"] = None if name is None else _text(name, "name")

    def tempo(self, cue_id):
        return self._cues[cue_id]["tempo"]

    def set_tempo(self, cue_id, tempo):
        """None leaves the tempo as it is when the cue starts."""
        self._cues[cue_id]["tempo"] = None if tempo is None else _tempo(tempo)

    # -- parts -------------------------------------------------------------
    def parts(self, cue_id):
        """A copy of {number: {"time": timing, "keys": set}}, by number."""
        return {n: {"time": dict(p["time"]), "keys": set(p["keys"])}
                for n, p in sorted(self._cues[cue_id]["parts"].items())}

    def set_part_time(self, cue_id, part, time):
        """A part that is not there is added, empty."""
        part, time = _part(part), _timing(time)
        if time is None:
            raise ValueError("a part must have a time")
        parts = self._cues[cue_id]["parts"]
        parts.setdefault(part, {"keys": set()})["time"] = time

    def put_in_part(self, cue_id, part, keys):
        """Put changes of the cue in a part that is there, taking them from any
        other. Nothing is moved on error."""
        cue = self._cues[cue_id]
        target = cue["parts"][_part(part)]  # KeyError if unknown
        keys = {_key(*k) for k in keys}
        if not keys <= cue["changes"].keys():
            raise ValueError("the cue has no change for the part")
        for other in cue["parts"].values():
            other["keys"] -= keys
        target["keys"] |= keys

    def take_from_parts(self, cue_id, keys):
        """Returns how many of the keys were in a part."""
        keys, count = set(keys), 0
        for part in self._cues[cue_id]["parts"].values():
            count += len(part["keys"] & keys)
            part["keys"] -= keys
        return count

    def remove_part(self, cue_id, part):
        """Its changes stay in the cue. Returns whether it was there."""
        return self._cues[cue_id]["parts"].pop(_part(part), None) is not None

    def _load_parts(self, cue_id, value):
        if value is None:
            return
        if not isinstance(value, dict):
            raise ValueError("parts must be an object")
        placed = set()
        for name, part in value.items():
            number = int(name)
            if str(number) != name:
                raise ValueError("part number must be 1 to 99")
            if not isinstance(part, dict) or not isinstance(part["keys"], list):
                raise ValueError("keys must be a list")
            keys = [_key(k["fixture"], k["attribute"]) for k in part["keys"]]
            if len(set(keys)) != len(keys) or placed & set(keys):
                raise ValueError("a key is in a part twice")
            placed |= set(keys)
            self.set_part_time(cue_id, number, part["time"])
            self.put_in_part(cue_id, number, keys)

    # -- editing -----------------------------------------------------------
    def _next_id(self, cue_id):
        order = self.order()
        i = order.index(cue_id)
        return order[i + 1] if i + 1 < len(order) else None

    def set_value(self, cue_id, fixture, attribute, value, cue_only=False):
        """Record a value in a cue. With cue_only, later cues are unaffected:
        the following cue gets the value this cue had before the edit (or a
        release), unless it already changes it."""
        key = _key(fixture, attribute)
        _value(value)
        cue = self._cues[cue_id]
        nxt = self._next_id(cue_id)
        if cue_only and nxt is not None and key not in self._cues[nxt]["changes"] \
                and not self._cues[nxt]["block"]:
            prev = self.state_at(cue_id).get(key)
            self._cues[nxt]["changes"][key] = RELEASE if prev is None else prev[0]
            if prev is not None and key in self._cues[prev[1]]["links"]:
                self._cues[nxt]["links"][key] = self._cues[prev[1]]["links"][key]
        cue["changes"][key] = value
        cue["links"].pop(key, None)

    def release(self, cue_id, fixture, attribute):
        key = _key(fixture, attribute)
        cue = self._cues[cue_id]
        cue["links"].pop(key, None)
        if cue["block"]:
            cue["changes"].pop(key, None)  # absent from a block means released
            _trim_parts(cue)
        else:
            cue["changes"][key] = RELEASE

    def make_block(self, cue_id):
        """Record the full tracked state in the cue and mark it as a block."""
        cue = self._cues[cue_id]
        state = self.state_at(cue_id)
        cue["links"] = {k: self._cues[src]["links"][k] for k, (_v, src) in state.items()
                        if k in self._cues[src]["links"]}
        cue["changes"] = {k: v for k, (v, _src) in state.items()}
        cue["block"] = True
        _trim_parts(cue)

    def delete_cue(self, cue_id):
        """Remove a cue. The next cue takes over what it set, so the state of
        every other cue stays the same."""
        cue = self._cues[cue_id]
        nxt = self._cues.get(self._next_id(cue_id))
        if nxt is not None and not nxt["block"]:
            for key, value in cue["changes"].items():
                if key not in nxt["changes"]:
                    nxt["changes"][key] = value
                    if key in cue["links"]:
                        nxt["links"][key] = cue["links"][key]
            if cue["block"]:
                nxt["block"] = True
                nxt["changes"] = {k: v for k, v in nxt["changes"].items()
                                  if v is not RELEASE}
                _trim_parts(nxt)
        del self._cues[cue_id]

    # -- presets -----------------------------------------------------------
    def links(self, cue_id):
        """A copy of {(fixture, attribute): preset name}."""
        return dict(self._cues[cue_id]["links"])

    def link(self, cue_id, fixture, attribute, preset):
        """Say that a value recorded in this cue comes from a preset."""
        key = _key(fixture, attribute)
        cue = self._cues[cue_id]
        if cue["changes"].get(key) is RELEASE:
            raise ValueError("no value to link")
        cue["links"][key] = _text(preset, "preset")

    def update_links(self, preset, values):
        """Write new preset values, {(fixture, attribute): value}, to every cue
        linked to it. A key that is not in values keeps its value and loses the
        link. Returns the number of values changed."""
        for value in values.values():
            _value(value)
        changed = 0
        for cue in self._cues.values():
            for key in [k for k, name in cue["links"].items() if name == preset]:
                if key not in values:
                    del cue["links"][key]
                elif cue["changes"][key] != values[key]:
                    cue["changes"][key] = values[key]
                    changed += 1
        return changed

    # -- tracking ----------------------------------------------------------
    @staticmethod
    def _apply(state, cue_id, cue):
        if cue["block"]:
            state.clear()
        for key, value in cue["changes"].items():
            if value is RELEASE:
                state.pop(key, None)
            else:
                state[key] = (value, cue_id)

    def step(self, state, cue_id):
        """Return a new state after applying one cue to a previous state."""
        new = dict(state)
        self._apply(new, cue_id, self._cues[cue_id])
        return new

    def state_at(self, cue_id):
        """Full state at a cue: {(fixture, attribute): (value, source cue id)}."""
        self._cues[cue_id]
        state = {}
        for cid in self.order():
            self._apply(state, cid, self._cues[cid])
            if cid == cue_id:
                return state

    # -- persistence -------------------------------------------------------
    def dumps(self):
        rows = []
        for cid in self.order():
            cue = self._cues[cid]
            rows.append({
                "id": cid, "number": cue["number"], "block": cue["block"],
                "changes": [{"fixture": f, "attribute": a, "value": v}
                            for (f, a), v in sorted(cue["changes"].items())]})
            for change in rows[-1]["changes"]:
                key = (change["fixture"], change["attribute"])
                if key in cue["links"]:
                    change["preset"] = cue["links"][key]
            for name in ("timing", "follow_us", "hang_us", "name", "tempo"):
                if cue[name] is not None:
                    rows[-1][name] = cue[name]
            if cue["times"]:
                rows[-1]["times"] = cue["times"]
            if cue["shifts"]:
                rows[-1]["shifts"] = cue["shifts"]
            if cue["mib"]:
                rows[-1]["mib"] = True
            if cue["assert"]:
                rows[-1]["assert"] = True
            if cue["parts"]:
                # names as text, so that they sort as such
                rows[-1]["parts"] = {
                    str(n): {"time": p["time"],
                             "keys": [{"fixture": f, "attribute": a}
                                      for f, a in sorted(p["keys"])]}
                    for n, p in cue["parts"].items()}
        return json.dumps(rows, sort_keys=True, separators=(",", ":"))

    @classmethod
    def loads(cls, text):
        result = cls()
        for row in json.loads(text):
            if type(row["block"]) is not bool:
                raise ValueError("block must be a boolean")
            changes = {(c["fixture"], c["attribute"]): c["value"]
                       for c in row["changes"]}
            if len(changes) != len(row["changes"]):
                raise ValueError("duplicate change in cue " + str(row["id"]))
            result.add_cue(row["id"], row["number"], changes)
            result._cues[row["id"]]["block"] = row["block"]
            for c in row["changes"]:
                if c.get("preset") is not None:
                    result.link(row["id"], c["fixture"], c["attribute"], c["preset"])
            result.set_timing(row["id"], row.get("timing"))
            result._cues[row["id"]]["times"] = _own_times(row.get("times"))
            result._cues[row["id"]]["shifts"] = _shifts(row.get("shifts"))
            result.set_mib(row["id"], row.get("mib", False))
            result.set_assert(row["id"], row.get("assert", False))
            result.set_follow(row["id"], row.get("follow_us"))
            if row.get("follow_us") is not None and row.get("hang_us") is not None:
                raise ValueError("a cue cannot have both a follow and a hang")
            result.set_hang(row["id"], row.get("hang_us"))
            result.set_name(row["id"], row.get("name"))
            result.set_tempo(row["id"], row.get("tempo"))
            result._load_parts(row["id"], row.get("parts"))
        return result
