"""Virtual patch: maps stable fixture IDs to universe/address ranges.

A fixture with several start addresses has a range for each, called its parts 1,
2 and so on. Most fixtures only have part 1.
"""
import json

UNIVERSE_SIZE = 512


def _int(value, name):
    if type(value) is not int:
        raise ValueError(name + " must be an integer")
    return value


class Patch:
    def __init__(self):
        self._entries = {}  # (fixture id, part) -> (universe, address, channels)

    def add(self, fixture_id, universe, address, channels, part=1):
        if not isinstance(fixture_id, str) or not fixture_id:
            raise ValueError("fixture id must be a non-empty string")
        if _int(part, "part") < 1:
            raise ValueError("part must be >= 1")
        if (fixture_id, part) in self._entries:
            raise ValueError("fixture already patched")
        if _int(universe, "universe") < 1:
            raise ValueError("universe must be >= 1")
        if _int(channels, "channels") < 1:
            raise ValueError("channels must be >= 1")
        if _int(address, "address") < 1 or address + channels - 1 > UNIVERSE_SIZE:
            raise ValueError("address range outside 1..512")
        for (other, _), (u, a, c) in self._entries.items():
            if u == universe and address < a + c and a < address + channels:
                raise ValueError("channel collision with " + other)
        self._entries[fixture_id, part] = (universe, address, channels)

    def get(self, fixture_id):
        """Where part 1 is."""
        return self._entries[fixture_id, 1]

    def parts(self, fixture_id):
        """{part: (universe, address, channels)}, empty if it is not patched."""
        return {p: at for (f, p), at in sorted(self._entries.items())
                if f == fixture_id}

    def entries(self):
        """Return a list of (fixture_id, universe, address, channels), one for
        each part.

        Deterministic: sorted by universe, address, then id. The list is a
        snapshot, so callers cannot change the patch through it.
        """
        return [(f, u, a, c) for u, a, c, f in sorted(
            (u, a, c, f) for (f, _), (u, a, c) in self._entries.items())]

    def dumps(self):
        """Deterministic output: sorted by universe, address, then id."""
        rows = sorted((u, a, c, f, p)
                      for (f, p), (u, a, c) in self._entries.items())
        return json.dumps(
            [{"fixture": f, "universe": u, "address": a, "channels": c,
              **({"part": p} if p > 1 else {})}
             for u, a, c, f, p in rows],
            sort_keys=True, separators=(",", ":"))

    @classmethod
    def loads(cls, text):
        patch = cls()
        for row in json.loads(text):
            patch.add(row["fixture"], row["universe"], row["address"], row["channels"],
                      row.get("part", 1))
        return patch
