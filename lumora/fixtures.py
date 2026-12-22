"""Fixture registry with stable IDs independent of user-visible numbers."""
import json
import uuid


def _check_number(number):
    # bool is a subclass of int, so compare the exact type.
    if type(number) is not int or number < 1:
        raise ValueError("fixture number must be a positive integer")


def _unique_object(pairs):
    # json.loads silently keeps the last of any repeated keys.
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError("duplicate stable id")
    return result


class FixtureRegistry:
    def __init__(self):
        self._numbers = {}  # stable id -> fixture number

    def add(self, number, stable_id=None):
        _check_number(number)
        stable_id = stable_id or uuid.uuid4().hex
        if stable_id in self._numbers:
            raise ValueError("duplicate stable id")
        if number in self._numbers.values():
            raise ValueError("duplicate fixture number")
        self._numbers[stable_id] = number
        return stable_id

    def number(self, stable_id):
        return self._numbers[stable_id]

    def renumber(self, mapping):
        """mapping: stable id -> new number. Applied atomically."""
        new = {**self._numbers, **mapping}
        if set(mapping) - set(self._numbers):
            raise KeyError("unknown stable id")
        for number in mapping.values():
            _check_number(number)
        if len(set(new.values())) != len(new):
            raise ValueError("duplicate fixture number")
        self._numbers = new

    def dumps(self):
        return json.dumps(self._numbers, sort_keys=True)

    @classmethod
    def loads(cls, text):
        pairs = json.loads(text, object_pairs_hook=_unique_object)
        reg = cls()
        for stable_id, number in pairs.items():
            reg.add(number, stable_id)
        return reg
