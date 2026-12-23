import os, sys, unittest
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from lumora.merge import Merger


def make(**prios):
    m = Merger()
    for s, p in prios.items():
        m.add_source(s, p)
    return m


class ValueMerge(unittest.TestCase):
    def test_priority_beats_value(self):
        m = make(a=1, b=5)
        m.set_value("a", "f1", "dim", 60000)
        m.set_value("b", "f1", "dim", 100)
        self.assertEqual(m.resolve(), {("f1", "dim"): (100, "b")})

    def test_htp_and_lowest(self):
        m = make(a=1, b=1)
        m.set_mode("pan", "lowest")
        for s, v in (("a", 300), ("b", 40000)):
            m.set_value(s, "f1", "dim", v)
            m.set_value(s, "f1", "pan", v)
        self.assertEqual(m.resolve(), {("f1", "dim"): (40000, "b"),
                                       ("f1", "pan"): (300, "a")})

    def test_ltp_uses_activation_counter(self):
        m = make(a=1, b=1)
        m.set_mode("col", "ltp")
        m.set_value("a", "f1", "col", 10, activation=7)
        m.set_value("b", "f1", "col", 20, activation=3)
        self.assertEqual(m.resolve()[("f1", "col")], (10, "a"))
        m.set_value("b", "f1", "col", 20, activation=8)
        self.assertEqual(m.resolve()[("f1", "col")], (20, "b"))

    def test_deterministic_ties(self):
        for mode in ("htp", "ltp", "lowest"):
            m = make(zed=1, abe=1)
            m.set_mode("x", mode)
            m.set_value("zed", "f", "x", 5, activation=2)
            m.set_value("abe", "f", "x", 5, activation=2)
            self.assertEqual(m.resolve()[("f", "x")], (5, "abe"), mode)

    def test_programmer_overrides_until_cleared(self):
        m = make(a=100)
        m.set_value("a", "f1", "dim", 500)
        m.set_programmer("f1", "dim", 0)
        self.assertEqual(m.resolve()[("f1", "dim")], (0, "programmer"))
        m.set_programmer("f1", "pan", 9)
        m.clear_programmer("f1", "dim")
        self.assertEqual(m.resolve(), {("f1", "dim"): (500, "a"),
                                       ("f1", "pan"): (9, "programmer")})
        m.clear_programmer()
        self.assertEqual(m.resolve(), {("f1", "dim"): (500, "a")})

    def test_clear_value(self):
        m = make(a=1, b=2)
        m.set_value("a", "f", "dim", 1)
        m.set_value("b", "f", "dim", 2)
        m.clear_value("b", "f", "dim")
        self.assertEqual(m.resolve(), {("f", "dim"): (1, "a")})
        m.clear_value("a", "f", "dim")
        self.assertEqual(m.resolve(), {})

    def test_rejected_input_leaves_state(self):
        m = make(a=1)
        m.set_value("a", "f", "dim", 7)
        m.set_programmer("f", "pan", 8)
        before = m.resolve()
        bad = [
            lambda: m.set_value("a", "f", "dim", 65536),
            lambda: m.set_value("a", "f", "dim", -1),
            lambda: m.set_value("a", "f", "dim", True),
            lambda: m.set_value("a", "f", "dim", 1.5),
            lambda: m.set_value("a", "f", "dim", 1, activation="x"),
            lambda: m.set_value("nope", "f", "dim", 1),
            lambda: m.set_value("a", "", "dim", 1),
            lambda: m.set_value("a", "f", "", 1),
            lambda: m.set_programmer("f", "pan", 65536),
            lambda: m.set_programmer("", "pan", 1),
            lambda: m.set_mode("dim", "add"),
            lambda: m.add_source("programmer", 1),
            lambda: m.add_source("b", 1.0),
            lambda: m.add_source("", 1),
        ]
        for i, call in enumerate(bad):
            with self.subTest(i=i), self.assertRaises(ValueError):
                call()
        self.assertEqual(m.resolve(), before)
        self.assertEqual(before, {("f", "dim"): (7, "a"), ("f", "pan"): (8, "programmer")})
        m.set_value("a", "f", "dim", 0)
        m.set_value("a", "f", "dim", 65535)
        self.assertEqual(m.resolve()[("f", "dim")], (65535, "a"))

    def test_clear_programmer_by_fixture_or_attribute(self):
        def programmed():
            m = Merger()
            for f, a in [("f1", "dim"), ("f1", "pan"), ("f2", "dim")]:
                m.set_programmer(f, a, 5)
            return m
        for args, left in [
                ({"fixture": "f1"}, [("f2", "dim")]),
                ({"attribute": "dim"}, [("f1", "pan")]),
                ({"fixture": "f1", "attribute": "dim"}, [("f1", "pan"), ("f2", "dim")]),
                ({}, [])]:
            with self.subTest(args=args):
                m = programmed()
                m.clear_programmer(**args)
                self.assertEqual(sorted(m.resolve()), left)


if __name__ == "__main__":
    unittest.main()
