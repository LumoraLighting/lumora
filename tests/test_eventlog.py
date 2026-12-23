import os, sys, tempfile, unittest
from unittest import mock
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from lumora.eventlog import EventLog


def reducer(state, ev):
    if ev["type"] == "add":
        return state + [ev["payload"]]
    raise AssertionError(ev)


class EventLogTests(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.path = os.path.join(d.name, "log.jsonl")

    def read(self):
        with open(self.path, "rb") as f:
            return f.read()

    def write(self, data):
        with open(self.path, "wb") as f:
            f.write(data)

    def fold(self, log):
        return log.state(reducer, [])

    def test_literal_file_format(self):
        log = EventLog(self.path)
        self.assertEqual(log.append("add", {"b": 1, "a": [2]}, 10), 1)
        self.assertEqual(log.undo(11), 2)
        self.assertEqual(
            self.read(),
            b'{"payload":{"a":[2],"b":1},"seq":1,"ts":10,"type":"add","v":1}\n'
            b'{"payload":null,"seq":2,"ts":11,"type":"undo","v":1}\n')

    def test_undo_redo_and_persistence(self):
        log = EventLog(self.path)
        for i, x in enumerate("abc"):
            log.append("add", x, i)
        log.undo(3)
        log.undo(4)
        self.assertEqual(self.fold(log), ["a"])
        log.redo(5)
        self.assertEqual(self.fold(log), ["a", "b"])
        again = EventLog(self.path)
        self.assertEqual(self.fold(again), ["a", "b"])
        self.assertTrue(again.can_undo() and again.can_redo())
        again.redo(6)
        self.assertEqual(self.fold(EventLog(self.path)), ["a", "b", "c"])
        self.assertFalse(EventLog(self.path).can_redo())

    def test_new_event_clears_redo(self):
        log = EventLog(self.path)
        log.append("add", "a", 0)
        log.undo(1)
        log.append("add", "z", 2)
        self.assertFalse(log.can_redo())
        before = self.read()
        with self.assertRaises(ValueError):
            log.redo(3)
        self.assertEqual(self.read(), before)
        self.assertEqual(self.fold(EventLog(self.path)), ["z"])

    def test_rejected_input_leaves_state_unchanged(self):
        log = EventLog(self.path)
        with self.assertRaises(ValueError):
            log.undo(0)
        self.assertFalse(os.path.exists(self.path))
        log.append("add", "a", 1)
        before = self.read()
        for call in [lambda: log.append("undo", None, 2),
                     lambda: log.append("", 1, 2),
                     lambda: log.append("add", object(), 2),
                     lambda: log.append("add", float("nan"), 2),
                     lambda: log.append("add", "x", True),
                     lambda: log.append("add", "x", "now"),
                     lambda: log.redo(2)]:
            with self.assertRaises(ValueError):
                call()
        self.assertEqual(self.read(), before)
        self.assertEqual(len(log), 1)
        self.assertEqual(self.fold(log), ["a"])
        self.assertEqual(log.append("add", "b", 3), 2)

    def test_incomplete_final_line_ignored_reported_then_dropped(self):
        log = EventLog(self.path)
        log.append("add", "a", 0)
        good = self.read()
        self.write(good + b'{"payload":"b","se')
        crashed = EventLog(self.path)
        self.assertEqual(crashed.ignored_tail, '{"payload":"b","se')
        self.assertEqual(self.fold(crashed), ["a"])
        self.assertEqual(self.read(), good + b'{"payload":"b","se')
        crashed.append("add", "c", 1)
        self.assertIsNone(crashed.ignored_tail)
        reopened = EventLog(self.path)
        self.assertIsNone(reopened.ignored_tail)
        self.assertEqual(self.fold(reopened), ["a", "c"])
        self.assertEqual(self.read().count(b"\n"), 2)

    def test_complete_json_without_newline_is_incomplete(self):
        self.write(b'{"payload":"a","seq":1,"ts":0,"type":"add","v":1}')
        log = EventLog(self.path)
        self.assertEqual(len(log), 0)
        self.assertIsNotNone(log.ignored_tail)

    def test_corruption_rejected(self):
        ok1 = b'{"payload":"a","seq":1,"ts":0,"type":"add","v":1}\n'
        ok2 = b'{"payload":"b","seq":2,"ts":0,"type":"add","v":1}\n'
        cases = {
            "bad json in middle": b"garbage\n" + ok2,
            "bad json before tail": ok1 + b"{oops\n" + b"x",
            "gap": ok1 + b'{"payload":"c","seq":3,"ts":0,"type":"add","v":1}\n',
            "duplicate seq": ok1 + ok1,
            "starts at 2": ok2,
            "bad version": b'{"payload":"a","seq":1,"ts":0,"type":"add","v":2}\n',
            "missing key": b'{"seq":1,"ts":0,"type":"add","v":1}\n',
            "extra key": b'{"x":1,"payload":"a","seq":1,"ts":0,"type":"add","v":1}\n',
            "bool seq": b'{"payload":"a","seq":true,"ts":0,"type":"add","v":1}\n',
            "undo nothing": b'{"payload":null,"seq":1,"ts":0,"type":"undo","v":1}\n',
            "redo nothing": ok1 + b'{"payload":null,"seq":2,"ts":0,"type":"redo","v":1}\n',
            "not object": b"[1]\n",
        }
        for name, data in cases.items():
            with self.subTest(name):
                self.write(data)
                with self.assertRaises(ValueError):
                    EventLog(self.path)
                self.assertEqual(self.read(), data)

    def test_reducer_cannot_mutate_log(self):
        log = EventLog(self.path)
        log.append("add", {"n": 1}, 0)

        def bad(state, ev):
            ev["payload"]["n"] = 99
            return state
        log.state(bad, None)
        self.assertEqual(log.active_events()[0]["payload"], {"n": 1})

    def test_deterministic(self):
        log = EventLog(self.path)
        for i in range(5):
            log.append("add", i, i)
        log.undo(5)
        self.assertEqual(self.fold(log), self.fold(EventLog(self.path)))
        self.assertEqual(self.fold(log), [0, 1, 2, 3])

    def test_failed_write_does_not_corrupt_log(self):
        for truncate_fails in (False, True):
            with self.subTest(truncate_fails=truncate_fails):
                self.write(b"")
                log = EventLog(self.path)
                log.append("add", 1, 0)
                error = OSError("disk")
                with mock.patch("os.fsync", side_effect=error), \
                     mock.patch("os.truncate", side_effect=error if truncate_fails
                                else os.truncate):
                    with self.assertRaises(OSError):
                        log.append("add", 2, 1)
                self.assertEqual(self.fold(log), [1])
                log.append("add", 3, 2)
                self.assertEqual(self.fold(EventLog(self.path)), [1, 3])


if __name__ == "__main__":
    unittest.main()
