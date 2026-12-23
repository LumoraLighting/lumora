"""Cue list with tracking. Reference implementation of behaviour only.

Each cue stores only changed 16-bit values per (fixture id, attribute).
Values track forward until changed or released. A block cue stores the full
tracked state and stops earlier edits passing through.
"""
import json
import re
from decimal import Decimal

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


def _key(fixture, attribute):
    return (_text(fixture, "fixture id"), _text(attribute, "attribute"))


class CueList:
    def __init__(self):
        self._cues = {}  # id -> {"number": str, "block": bool, "changes": {key: int|None}}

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
        self._cues[cue_id] = {"number": number, "block": False, "changes": clean}

    def renumber(self, cue_id, number):
        self._cues[cue_id]  # KeyError if unknown
        self._check_number(number, ignore_id=cue_id)
        self._cues[cue_id]["number"] = number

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
        cue["changes"][key] = value

    def release(self, cue_id, fixture, attribute):
        key = _key(fixture, attribute)
        cue = self._cues[cue_id]
        if cue["block"]:
            cue["changes"].pop(key, None)  # absent from a block means released
        else:
            cue["changes"][key] = RELEASE

    def make_block(self, cue_id):
        """Record the full tracked state in the cue and mark it as a block."""
        cue = self._cues[cue_id]
        cue["changes"] = {k: v for k, (v, _src) in self.state_at(cue_id).items()}
        cue["block"] = True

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
        return result
