import os, sys, unittest
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from lumora.fixtures import FixtureRegistry


class StableIds(unittest.TestCase):
    def test_references_survive_renumbering(self):
        r = FixtureRegistry()
        a, b = r.add(1), r.add(2)
        r.renumber({a: 2, b: 1})
        self.assertEqual((r.number(a), r.number(b)), (2, 1))

    def test_duplicate_ids_rejected(self):
        r = FixtureRegistry()
        r.add(1, "x")
        with self.assertRaises(ValueError):
            r.add(2, "x")
        with self.assertRaises(ValueError):
            r.add(1)

    def test_duplicate_renumber_is_atomic(self):
        r = FixtureRegistry()
        a, b = r.add(1), r.add(2)
        with self.assertRaises(ValueError):
            r.renumber({a: 5, b: 5})
        self.assertEqual((r.number(a), r.number(b)), (1, 2))

    def test_round_trip(self):
        r = FixtureRegistry()
        a = r.add(1)
        r.renumber({a: 7})
        r2 = FixtureRegistry.loads(r.dumps())
        self.assertEqual(r2.number(a), 7)
        self.assertEqual(r2.dumps(), r.dumps())

    def test_load_duplicate_numbers_rejected(self):
        with self.assertRaises(ValueError):
            FixtureRegistry.loads('{"a": 1, "b": 1}')

    def test_load_duplicate_ids_rejected(self):
        with self.assertRaises(ValueError):
            FixtureRegistry.loads('{"a": 1, "a": 2}')

    def test_invalid_numbers_rejected(self):
        for bad in (0, -1, 1.5, "1", None, True):
            with self.subTest(number=bad):
                r = FixtureRegistry()
                a = r.add(1)
                with self.assertRaises(ValueError):
                    r.add(bad)
                with self.assertRaises(ValueError):
                    r.renumber({a: bad})
                self.assertEqual(r.number(a), 1)
