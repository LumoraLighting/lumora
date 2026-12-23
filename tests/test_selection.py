import os, sys, unittest
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from lumora.selection import NamedGroups, Selection

ABCDE = ["a", "b", "c", "d", "e"]


class SelectionOps(unittest.TestCase):
    def test_add_remove_order(self):
        s = Selection(["c", "a"])
        s.add("b")
        self.assertEqual(s.ids(), ["c", "a", "b"])
        s.remove("a")
        self.assertEqual(s.ids(), ["c", "b"])

    def test_rejected_input_leaves_state(self):
        s = Selection(["a", "b"])
        for call in (lambda: s.add("a"), lambda: s.add(""), lambda: s.add(1),
                     lambda: s.remove("z")):
            with self.assertRaises(ValueError):
                call()
        self.assertEqual(s.ids(), ["a", "b"])
        for bad in (["a", "a"], "abc", [1], [""]):
            with self.assertRaises(ValueError):
                Selection(bad)

    def test_reverse_and_ids_copy(self):
        s = Selection(ABCDE)
        self.assertEqual(s.reverse().ids(), ["e", "d", "c", "b", "a"])
        s.ids().append("z")
        self.assertEqual(s.ids(), ABCDE)

    def test_every_nth(self):
        s = Selection(ABCDE)
        self.assertEqual(s.every_nth(2).ids(), ["a", "c", "e"])
        self.assertEqual(s.every_nth(2, 1).ids(), ["b", "d"])
        self.assertEqual(s.every_nth(3, 9).ids(), [])
        for args in ((0,), (True,), (2, -1), (1.5,)):
            with self.assertRaises(ValueError):
                s.every_nth(*args)

    def test_blocks(self):
        s = Selection(ABCDE)
        self.assertEqual(s.blocks(2), [["a", "b"], ["c", "d"], ["e"]])
        self.assertEqual(s.blocks(9), [ABCDE])
        self.assertEqual(Selection().blocks(2), [])
        with self.assertRaises(ValueError):
            s.blocks(0)

    def test_groups_uneven(self):
        s = Selection(ABCDE)
        self.assertEqual(s.groups(2), [["a", "b", "c"], ["d", "e"]])
        self.assertEqual(s.groups(3), [["a", "b"], ["c", "d"], ["e"]])
        self.assertEqual(Selection(["a", "b"]).groups(3),
                         [["a"], ["b"], []])
        with self.assertRaises(ValueError):
            s.groups(0)

    def test_wings(self):
        self.assertEqual(Selection(ABCDE).wings(),
                         (["a", "b"], ["c"], ["e", "d"]))
        self.assertEqual(Selection(ABCDE[:4]).wings(),
                         (["a", "b"], [], ["d", "c"]))
        self.assertEqual(Selection(["a"]).wings(), ([], ["a"], []))
        self.assertEqual(Selection().wings(), ([], [], []))


class Groups(unittest.TestCase):
    def test_round_trip_deterministic(self):
        g = NamedGroups()
        g.set("wash", ["c", "a"])
        g.set("front", ["b"])
        text = '{"front":["b"],"wash":["c","a"]}'
        self.assertEqual(g.dumps(), text)
        self.assertEqual(NamedGroups.loads(text).dumps(), text)
        self.assertEqual(NamedGroups.loads(text).get("wash"), ["c", "a"])

    def test_rejects_duplicates_and_bad_input(self):
        for text in ('{"x":["a"],"x":["b"]}', '{"x":["a","a"]}', '[]',
                     '{"x":"a"}', '{"":["a"]}', '{"x":[1]}'):
            with self.subTest(text=text), self.assertRaises(ValueError):
                NamedGroups.loads(text)

    def test_set_rejection_keeps_state(self):
        g = NamedGroups()
        g.set("x", ["a"])
        with self.assertRaises(ValueError):
            g.set("x", ["b", "b"])
        self.assertEqual(g.get("x"), ["a"])
        self.assertEqual(g.names(), ["x"])


if __name__ == "__main__":
    unittest.main()
