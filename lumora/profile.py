"""Fixture profiles: map named attributes to DMX channel offsets.

A profile describes one mode of one fixture type. Each attribute has a coarse
channel offset (1-based, relative to the fixture address), an optional fine
channel offset (need not be adjacent) and a 16-bit default value.

An attribute also has a transition, which says how it may change:
"fade" (the default), "snap" (goes straight to a new value, never through the
values between) or "locked" (always renders the default; values are rejected).

A fixture that mixes red, green and blue has the attributes cyan, magenta and
yellow like any other, listed in `inverted`: the channel is full when the
attribute is zero. One without a dimmer channel lists the attributes that its
"dimmer" scales in `dimmed`. It then has that attribute, with default 0.

The attributes of the cells of an LED bar are called cyan.1, cyan.2 and so on.
If `dimmed` lists one of cell 3, that cell gets a "dimmer.3", full by default.
The "dimmer" of the whole bar scales it too, unless that is a channel, because
then the fixture does it.

A fixture with several start addresses lists the number of channels at each of
them in `parts`. The offsets go on from one part to the next: with parts [24, 1],
offset 25 is the first channel at the second address.

An attribute can tell what it is in real life with `physical`: what the values 0
and 65535 stand for, in degrees (deg) or kelvin (K). What is between them follows
a straight line. Nothing that is sent depends on it.

`render_frames` turns a Patch, profiles and values into 512-byte frames.
Values use the key shape {(fixture_id, attribute): value}. Results from
other modules carry a source as well, so strip it first:

    values = {k: v for k, (v, _src) in merger.resolve().items()}
    values = {k: v for k, (v, _src) in cues.state_at(cue_id).items()}
"""
import json
import math
import re

from lumora.patch import UNIVERSE_SIZE

MAX_VALUE = 65535
TRANSITIONS = ("fade", "snap", "locked")
UNITS = ("deg", "K")  # of `physical`
DIMMER = "dimmer"  # made by profiles with `dimmed`


def _cell(name):
    """(attribute, cell number as text), or (name, None)."""
    found = re.fullmatch(r"(.+)\.([1-9][0-9]*)", name, re.DOTALL)
    return found.groups() if found else (name, None)


def _int(value, name):
    if type(value) is not int:
        raise ValueError(name + " must be an integer")
    return value


def _text(value, name):
    if not isinstance(value, str) or not value:
        raise ValueError(name + " must be a non-empty string")
    return value


def _level(value, name="value"):
    if not 0 <= _int(value, name) <= MAX_VALUE:
        raise ValueError(name + " must be 0..65535")
    return value


def _real(real):
    if not isinstance(real, dict) or real.get("unit") not in UNITS:
        raise ValueError("physical must have the unit deg or K")
    ends = []
    for key in ("from", "to"):
        n = real.get(key)
        if isinstance(n, bool) or not isinstance(n, (int, float)) \
                or not abs(n) <= 100000:
            raise ValueError("physical goes up to 100000")
        ends.append(math.floor(n * 1000 + 0.5))
    if ends[0] == ends[1]:
        raise ValueError("physical must have two different ends")
    return (*ends, real["unit"])


def _short(thousandths):
    whole, rest = divmod(thousandths, 1000)
    return thousandths / 1000 if rest else whole


class Profile:
    def __init__(self, manufacturer, model, mode, channels, attributes,
                 inverted=(), dimmed=(), parts=None, physical=None, cell_um=None):
        """attributes: list of (name, coarse, fine or None, default).

        A fifth value, the transition, is optional. physical: {name: {"from",
        "to", "unit"}}, what the values 0 and 65535 are in the real world.
        """
        self.manufacturer = _text(manufacturer, "manufacturer")
        self.model = _text(model, "model")
        self.mode = _text(mode, "mode")
        self.channels = _int(channels, "channels")
        if parts is not None and (not isinstance(parts, (list, tuple))
                                  or len(parts) < 2):
            raise ValueError("parts must be a list of two or more")
        self.parts = list(parts or [channels])  # channels at each address
        for count in self.parts:
            if not 1 <= _int(count, "channels") <= UNIVERSE_SIZE:
                raise ValueError("channels must be 1..512")
        if sum(self.parts) != channels:
            raise ValueError("parts must add up to channels")
        self._attrs = {}  # name -> (coarse, fine, default)
        self._transitions = {}  # name -> one of TRANSITIONS
        used = set()
        for row in attributes:
            name, coarse, fine, default = row[:4]
            transition, = row[4:] or ("fade",)
            if transition not in TRANSITIONS:
                raise ValueError("unknown transition: %r" % (transition,))
            if _text(name, "attribute name") in self._attrs:
                raise ValueError("duplicate attribute name: " + name)
            offsets = [_int(coarse, "coarse offset")]
            if fine is not None:
                offsets.append(_int(fine, "fine offset"))
            for off in offsets:
                if not 1 <= off <= channels:
                    raise ValueError("offset outside channel count")
                if off in used:
                    raise ValueError("channel %d used twice" % off)
                used.add(off)
            self._attrs[name] = (coarse, fine, _level(default, "default"))
            self._transitions[name] = transition
        self.inverted = self._names(inverted)
        self.dimmed = self._names(dimmed)
        self._made = {}  # dimmers without a channel -> default
        self._scaled = {}  # dimmed name -> dimmer of its cell or None
        whole = bool(self.dimmed) and DIMMER not in self._attrs
        if whole:
            self._made[DIMMER] = 0
        for name in self.dimmed:
            attribute, cell = _cell(name)
            dimmer = None
            if cell and attribute != DIMMER:
                dimmer = "%s.%s" % (DIMMER, cell)
                self._made[dimmer] = MAX_VALUE
            if dimmer in self._attrs or not (dimmer or whole):
                raise ValueError("dimmed attributes have no dimmer channel")
            self._scaled[name] = dimmer
        self._physical = {}  # name -> (from, to, unit), in thousandths
        for name, real in (physical or {}).items():
            if name not in self._attrs:
                raise ValueError("unknown attribute: " + name)
            self._physical[name] = _real(real)

        cells = {_cell(name)[1] for name in self._attrs}
        self.cell_um = {}
        if cell_um is not None:
            if not isinstance(cell_um, dict):
                raise ValueError("invalid cell position")
            for key, xyz in cell_um.items():
                if (not isinstance(key, str) or key not in cells
                        or not isinstance(xyz, list) or len(xyz) != 3
                        or any(abs(_int(x, "coordinate")) > 1_000_000_000 for x in xyz)):
                    raise ValueError("invalid cell position")
                self.cell_um[int(key)] = list(xyz)

    def _names(self, names):
        if not isinstance(names, (list, tuple)):
            raise ValueError("inverted and dimmed must be lists")
        for name in names:
            if _text(name, "attribute name") not in self._attrs:
                raise ValueError("unknown attribute: " + name)
        if len(set(names)) != len(names):
            raise ValueError("attribute listed twice")
        return sorted(names)

    def _makes(self, attribute):
        return attribute in self._made

    def attributes(self):
        """Sorted list of (name, coarse, fine, default), those with channels."""
        return [(n,) + self._attrs[n] for n in sorted(self._attrs)]

    def has(self, attribute):
        return self._makes(attribute) or attribute in self._attrs

    def default(self, attribute):
        if self._makes(attribute):
            return self._made[attribute]
        return self._attrs[attribute][2]

    def transition(self, attribute):
        if self._makes(attribute):
            return "fade"
        return self._transitions[attribute]

    def _row(self, name, coarse, fine, default):
        row = {"name": name, "coarse": coarse, "fine": fine, "default": default}
        if name in self._physical:
            start, end, unit = self._physical[name]
            row["physical"] = {"from": _short(start), "to": _short(end),
                               "unit": unit}
        if self._transitions[name] != "fade":
            row["transition"] = self._transitions[name]
        return row

    def dumps(self):
        """Deterministic JSON, attributes sorted by name; "fade" is left out."""
        mixing = {"cell_um": self.cell_um, "inverted": self.inverted, "dimmed": self.dimmed,
                  "parts": self.parts if len(self.parts) > 1 else None}
        return json.dumps({
            **{k: v for k, v in mixing.items() if v},
            "manufacturer": self.manufacturer, "model": self.model,
            "mode": self.mode, "channels": self.channels,
            "attributes": [self._row(*a) for a in self.attributes()]},
            sort_keys=True, separators=(",", ":"))

    @classmethod
    def loads(cls, text):
        data = json.loads(text)
        if "cell_um" in data and not isinstance(data["cell_um"], dict):
            raise ValueError("invalid cell position")
        rows = [(r["name"], r["coarse"], r.get("fine"), r["default"],
                 r.get("transition", "fade"))
                for r in data["attributes"]]
        return cls(data["manufacturer"], data["model"], data["mode"],
                   data["channels"], rows,
                   data.get("inverted", []), data.get("dimmed", []),
                   data.get("parts"),
                   {r["name"]: r["physical"] for r in data["attributes"]
                    if r.get("physical") is not None},
                   data.get("cell_um"))

    def write(self, places, values):
        """Write this fixture's channels. places: (frame, 0-based index) of the
        first channel of each part."""
        def put(offset, byte):
            for (frame, base), count in zip(places, self.parts):
                if offset <= count:
                    frame[base + offset - 1] = byte
                    return
                offset -= count

        for name, (coarse, fine, default) in self._attrs.items():
            v = values.get(name, default)
            if name in self.inverted:
                v = MAX_VALUE - v
            if name in self._scaled:
                cell = self._scaled[name]
                v = v * values.get(cell, MAX_VALUE) // MAX_VALUE
                if DIMMER in self._made:
                    v = v * values.get(DIMMER, 0) // MAX_VALUE
            put(coarse, v >> 8)
            if fine is not None:
                put(fine, v & 0xFF)


def render_frames(patch, profiles, values):
    """Return {universe: 512-byte frame} for every patched universe.

    profiles: {fixture_id: Profile}. values: {(fixture_id, attribute): int}.
    Raises ValueError on any inconsistent input; nothing is modified.
    """
    entries = patch.entries()
    patched = {f for f, _u, _a, _c in entries}
    for fid in profiles:
        if fid not in patched:
            raise ValueError("profile for unknown fixture: %s" % fid)
    per_fixture = {}
    for key, value in values.items():
        fid, attr = key
        if fid not in patched:
            raise ValueError("value for unknown fixture: %s" % fid)
        if fid not in profiles:
            raise ValueError("fixture without profile: %s" % fid)
        if not profiles[fid].has(attr):
            raise ValueError("unknown attribute: %s.%s" % (fid, attr))
        if profiles[fid].transition(attr) == "locked":
            raise ValueError("locked attribute: %s.%s" % (fid, attr))
        per_fixture.setdefault(fid, {})[attr] = _level(value)
    frames = {}
    for fid, universe, _a, _c in entries:
        if fid not in profiles:
            raise ValueError("fixture without profile: %s" % fid)
        parts = patch.parts(fid)
        if [(p, c) for p, (_, _, c) in parts.items()] != \
                list(enumerate(profiles[fid].parts, 1)):
            raise ValueError("channel count differs from patch: %s" % fid)
        frames.setdefault(universe, bytearray(UNIVERSE_SIZE))
    for fid in patched:
        places = [(frames[u], a - 1) for u, a, _ in patch.parts(fid).values()]
        profiles[fid].write(places, per_fixture.get(fid, {}))
    return {u: bytes(f) for u, f in frames.items()}
