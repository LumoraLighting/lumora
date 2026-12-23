"""Persistent append-only event log with undo and redo (JSON Lines).

Each line: {"v":1,"seq":n,"type":str,"payload":json,"ts":number}.
Undo and redo are events of reserved type "undo" / "redo" with a null
payload. State is a fold of the *active* events (those not undone) through
a caller-supplied reducer, so the same file always gives the same state.
"""
import copy
import json
import os

VERSION = 1
UNDO, REDO = "undo", "redo"


def _check_ts(ts):
    if type(ts) not in (int, float) or ts != ts or ts in (float("inf"), float("-inf")):
        raise ValueError("timestamp must be a finite number")


class EventLog:
    def __init__(self, path):
        self.path = path
        self._events = []   # every event, including undo/redo
        self._active = []   # indexes into _events, oldest first
        self._redo = []     # indexes, most recently undone last
        self._good_size = 0  # bytes of valid complete lines
        self._dirty = False  # a failed write may have left bytes behind
        self.ignored_tail = None  # text of an incomplete final line, if any
        if os.path.exists(path):
            self._load()

    # -- loading -----------------------------------------------------
    def _load(self):
        with open(self.path, "rb") as f:
            data = f.read()
        lines = data.split(b"\n")
        tail = lines.pop()  # text after the last newline (b"" if clean)
        events, active, redo = [], [], []
        for n, raw in enumerate(lines, 1):
            ev = self._parse(raw, n, len(events) + 1)
            self._apply(ev, len(events), active, redo, "line %d" % n)
            events.append(ev)
        self._events, self._active, self._redo = events, active, redo
        self._good_size = len(data) - len(tail)
        if tail:
            self.ignored_tail = tail.decode("utf-8", "replace")

    @staticmethod
    def _parse(raw, n, expected_seq):
        try:
            ev = json.loads(raw.decode("utf-8"))
        except ValueError:
            raise ValueError("corrupt event log: line %d is not valid JSON" % n)
        if (type(ev) is not dict or set(ev) != {"v", "seq", "type", "payload", "ts"}
                or ev["v"] != VERSION or type(ev["type"]) is not str or not ev["type"]):
            raise ValueError("corrupt event log: line %d is malformed" % n)
        _check_ts(ev["ts"])
        if type(ev["seq"]) is not int or ev["seq"] != expected_seq:
            raise ValueError("corrupt event log: line %d has sequence %r, expected %d"
                             % (n, ev["seq"], expected_seq))
        return ev

    @staticmethod
    def _apply(ev, index, active, redo, where):
        if ev["type"] == UNDO:
            if not active:
                raise ValueError("corrupt event log: %s undoes nothing" % where)
            redo.append(active.pop())
        elif ev["type"] == REDO:
            if not redo:
                raise ValueError("corrupt event log: %s redoes nothing" % where)
            active.append(redo.pop())
        else:
            active.append(index)
            del redo[:]

    # -- writing -----------------------------------------------------
    def _write(self, ev):
        line = json.dumps(ev, sort_keys=True, separators=(",", ":")) + "\n"
        data = line.encode("ascii")
        # Append mode does not truncate; drop any incomplete tail first.
        dirty = self._dirty or self.ignored_tail is not None
        self._dirty = True
        try:
            with open(self.path, "ab") as f:
                if dirty:
                    f.truncate(self._good_size)
                f.write(data)
                f.flush()
                os.fsync(f.fileno())
        except OSError:
            # The event is rejected, so it must not reappear on reopen. If this
            # also fails, _dirty makes the next write remove the leftovers.
            try:
                os.truncate(self.path, self._good_size)
            except OSError:
                pass
            raise
        self._dirty = False
        self._good_size += len(data)
        self.ignored_tail = None

    def _record(self, etype, payload, ts):
        _check_ts(ts)
        ev = {"v": VERSION, "seq": len(self._events) + 1, "type": etype,
              "payload": payload, "ts": ts}
        try:
            ev = json.loads(json.dumps(ev, sort_keys=True, allow_nan=False))
        except (TypeError, ValueError):
            raise ValueError("payload must be JSON serializable")
        # Validate against a copy so a rejected event changes nothing.
        active, redo = list(self._active), list(self._redo)
        self._apply(ev, len(self._events), active, redo, "new event")
        self._write(ev)
        self._events.append(ev)
        self._active, self._redo = active, redo
        return ev["seq"]

    def append(self, etype, payload, ts):
        if type(etype) is not str or not etype or etype in (UNDO, REDO):
            raise ValueError("invalid event type")
        return self._record(etype, payload, ts)

    def undo(self, ts):
        if not self._active:
            raise ValueError("nothing to undo")
        return self._record(UNDO, None, ts)

    def redo(self, ts):
        if not self._redo:
            raise ValueError("nothing to redo")
        return self._record(REDO, None, ts)

    # -- reading -----------------------------------------------------
    def __len__(self):
        return len(self._events)

    def active_events(self):
        return [copy.deepcopy(self._events[i]) for i in self._active]

    def can_undo(self):
        return bool(self._active)

    def can_redo(self):
        return bool(self._redo)

    def state(self, reducer, initial):
        """Fold active events: state = reducer(state, event)."""
        state = copy.deepcopy(initial)
        for ev in self.active_events():
            state = reducer(state, ev)
        return state
