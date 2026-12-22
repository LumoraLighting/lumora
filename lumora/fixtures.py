"""Fixture registry with stable IDs independent of user-visible numbers."""
import json
import uuid


class FixtureRegistry:
    def __init__(self):
        self._numbers = {}  # stable id -> fixture number

    def add(self, number, stable_id=None):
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
        if len(set(new.values())) != len(new):
            raise ValueError("duplicate fixture number")
        self._numbers = new

    def dumps(self):
        return json.dumps(self._numbers, sort_keys=True)

    @classmethod
    def loads(cls, text):
        pairs = json.loads(text)
        reg = cls()
        for stable_id, number in pairs.items():
            reg.add(number, stable_id)
        return reg
