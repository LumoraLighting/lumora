import os, sys, unittest
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from lumora.patch import Patch


class VirtualPatch(unittest.TestCase):
    def test_range_limits(self):
        p = Patch()
        p.add("a", 1, 1, 512)
        for args in [("b", 1, 0, 1), ("b", 1, 513, 1), ("b", 2, 510, 4),
                     ("b", 0, 1, 1), ("b", 2, 1, 0), ("b", 2, True, 1),
                     ("b", 2, 1.5, 1), ("", 2, 1, 1)]:
            with self.subTest(args=args), self.assertRaises(ValueError):
                p.add(*args)

    def test_collisions(self):
        p = Patch()
        p.add("a", 1, 10, 5)  # 10..14
        for addr in (6, 10, 14):
            with self.assertRaises(ValueError):
                p.add("b", 1, addr, 5)
        p.add("b", 1, 15, 5)
        p.add("c", 2, 10, 5)  # other universe is fine
        with self.assertRaises(ValueError):
            p.add("a", 3, 1, 1)  # already patched

    def test_deterministic_output(self):
        rows = [("x", 2, 1, 4), ("y", 1, 20, 4), ("z", 1, 1, 4)]
        outs = set()
        for order in (rows, rows[::-1], rows[1:] + rows[:1]):
            p = Patch()
            for r in order:
                p.add(*r)
            outs.add(p.dumps())
        self.assertEqual(len(outs), 1)
        self.assertEqual(Patch.loads(outs.pop()).dumps(), p.dumps())

    def test_failed_add_leaves_patch_unchanged(self):
        p = Patch()
        p.add("a", 1, 1, 4)
        before = p.dumps()
        with self.assertRaises(ValueError):
            p.add("b", 1, 2, 4)
        self.assertEqual(p.dumps(), before)
