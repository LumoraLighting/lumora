import os, sys, unittest
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from lumora.patch import Patch
from lumora.fixtures import FixtureRegistry
from lumora.engine import compute_frames
from lumora.link import unregistered_fixtures


class Link(unittest.TestCase):
    def test_entries_literal_order(self):
        p = Patch()
        p.add("b", 2, 1, 2)
        p.add("c", 1, 5, 2)
        p.add("a", 1, 1, 4)
        self.assertEqual(p.entries(),
                         [("a", 1, 1, 4), ("c", 1, 5, 2), ("b", 2, 1, 2)])

    def test_entries_is_snapshot(self):
        p = Patch()
        p.add("a", 1, 1, 2)
        p.entries().append(("x", 1, 3, 2))
        self.assertEqual(p.entries(), [("a", 1, 1, 2)])

    def test_reports_unregistered_sorted(self):
        r = FixtureRegistry()
        r.add(1, "a")
        p = Patch()
        for i, f in enumerate(["z", "a", "m", "b"]):
            p.add(f, 1, 1 + 2 * i, 2)
        before = p.dumps(), r.dumps()
        self.assertEqual(unregistered_fixtures(p, r), ["b", "m", "z"])
        self.assertEqual((p.dumps(), r.dumps()), before)

    def test_all_registered(self):
        r = FixtureRegistry()
        r.add(1, "a")
        p = Patch()
        p.add("a", 1, 1, 2)
        self.assertEqual(unregistered_fixtures(p, r), [])
        self.assertEqual(unregistered_fixtures(Patch(), r), [])

    def test_renumber_keeps_patch_frames_and_report(self):
        r = FixtureRegistry()
        r.add(1, "a")
        r.add(2, "b")
        p = Patch()
        p.add("a", 1, 1, 2)
        p.add("b", 1, 3, 2)
        p.add("c", 1, 5, 2)
        vals = {"a": [0x0102], "b": [0x0304]}
        frames, dump = compute_frames(p, vals), p.dumps()
        r.renumber({"a": 2, "b": 1})
        self.assertEqual(unregistered_fixtures(p, r), ["c"])
        self.assertEqual(p.dumps(), dump)
        self.assertEqual(compute_frames(p, vals), frames)
        self.assertEqual(frames[1][:6], bytes([1, 2, 3, 4, 0, 0]))

    def test_rejected_frame_input_leaves_patch_unchanged(self):
        p = Patch()
        p.add("a", 1, 1, 2)
        dump = p.dumps()
        with self.assertRaises(ValueError):
            compute_frames(p, {"nope": [1]})
        self.assertEqual(p.dumps(), dump)


if __name__ == "__main__":
    unittest.main()
