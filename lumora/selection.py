"""Ordered fixture selections and named groups. Offline reference behaviour."""
import json


def _check_id(fixture_id):
    if not isinstance(fixture_id, str) or not fixture_id:
        raise ValueError("fixture id must be a non-empty string")


def _check_int(value, name, minimum):
    # bool is a subclass of int, so compare the exact type.
    if type(value) is not int or value < minimum:
        raise ValueError("%s must be an integer >= %d" % (name, minimum))


def _unique_ids(ids):
    if isinstance(ids, (str, bytes)):
        raise ValueError("ids must be a sequence of strings")
    ids = list(ids)
    for i in ids:
        _check_id(i)
    if len(set(ids)) != len(ids):
        raise ValueError("duplicate fixture id")
    return ids


class Selection:
    """An ordered list of unique stable fixture IDs.

    Mutators (add, remove) validate first and leave state unchanged on error.
    All other operations return new lists or Selections.
    """

    def __init__(self, ids=()):
        self._ids = _unique_ids(ids)

    def ids(self):
        return list(self._ids)

    def __len__(self):
        return len(self._ids)

    def __eq__(self, other):
        return isinstance(other, Selection) and self._ids == other._ids

    def add(self, fixture_id):
        """Append an ID at the end. Duplicates are rejected."""
        _check_id(fixture_id)
        if fixture_id in self._ids:
            raise ValueError("fixture already selected")
        self._ids.append(fixture_id)

    def remove(self, fixture_id):
        """Remove an ID, keeping the order of the rest. Unknown IDs are rejected."""
        if fixture_id not in self._ids:
            raise ValueError("fixture not selected")
        self._ids.remove(fixture_id)

    def reverse(self):
        """Return a new Selection in reverse order."""
        return Selection(self._ids[::-1])

    def every_nth(self, n, offset=0):
        """Return a new Selection of items at positions offset, offset+n, ...

        n >= 1 and offset >= 0 (zero-based). An offset past the end gives an
        empty selection.
        """
        _check_int(n, "n", 1)
        _check_int(offset, "offset", 0)
        return Selection(self._ids[offset::n])

    def blocks(self, size):
        """Split into consecutive lists of `size` IDs (size >= 1).

        If the length is not a multiple of size, the last block is shorter.
        An empty selection gives no blocks.
        """
        _check_int(size, "size", 1)
        return [self._ids[i:i + size] for i in range(0, len(self._ids), size)]

    def groups(self, count):
        """Split into exactly `count` consecutive lists (count >= 1).

        With length = q*count + r, the first r groups hold q+1 IDs and the
        rest hold q, so sizes differ by at most one and earlier groups are
        larger. If count exceeds the length, the trailing groups are empty.
        """
        _check_int(count, "count", 1)
        q, r = divmod(len(self._ids), count)
        out, start = [], 0
        for g in range(count):
            end = start + q + (1 if g < r else 0)
            out.append(self._ids[start:end])
            start = end
        return out

    def wings(self):
        """Return (left, centre, right) lists, symmetric about the middle.

        With length n, left is the first n//2 IDs and right is the last n//2
        IDs in reverse, so left[i] and right[i] mirror each other. centre holds
        the middle ID when n is odd and is empty when n is even.
        """
        n = len(self._ids)
        half = n // 2
        left = self._ids[:half]
        right = self._ids[n - half:][::-1]
        centre = self._ids[half:half + 1] if n % 2 else []
        return left, centre, right


class NamedGroups:
    """Named groups of stable IDs, each keeping its order."""

    def __init__(self):
        self._groups = {}  # name -> list of ids

    def set(self, name, ids):
        """Create or replace a group. Duplicate IDs in `ids` are rejected."""
        if not isinstance(name, str) or not name:
            raise ValueError("group name must be a non-empty string")
        self._groups[name] = _unique_ids(ids)

    def get(self, name):
        return list(self._groups[name])

    def remove(self, name):
        del self._groups[name]

    def names(self):
        return sorted(self._groups)

    def dumps(self):
        """Deterministic JSON: names sorted, IDs in stored order."""
        return json.dumps({n: self._groups[n] for n in sorted(self._groups)},
                          separators=(",", ":"))

    @classmethod
    def loads(cls, text):
        """Parse dumps() output. Duplicate names or IDs raise ValueError."""
        def no_dupes(pairs):
            result = dict(pairs)
            if len(result) != len(pairs):
                raise ValueError("duplicate group name")
            return result
        data = json.loads(text, object_pairs_hook=no_dupes)
        if not isinstance(data, dict):
            raise ValueError("expected a JSON object")
        groups = cls()
        for name, ids in data.items():
            if not isinstance(ids, list):
                raise ValueError("group ids must be a list")
            groups.set(name, ids)
        return groups
