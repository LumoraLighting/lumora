import os, sys, unittest
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from lumora.cues import CueList, RELEASE, delays

A, B = ("f1", "dim"), ("f1", "pan")


def basic():
    c = CueList()
    c.add_cue("a", "1", {A: 100, B: 200})
    c.add_cue("b", "2", {A: 300})
    c.add_cue("c", "3", {B: RELEASE})
    return c


class Cues(unittest.TestCase):
    def test_tracking_and_sources(self):
        c = basic()
        self.assertEqual(c.state_at("a"), {A: (100, "a"), B: (200, "a")})
        self.assertEqual(c.state_at("b"), {A: (300, "b"), B: (200, "a")})
        self.assertEqual(c.state_at("c"), {A: (300, "b")})

    def test_decimal_numbers_sort_numerically(self):
        c = CueList()
        for cid, n in [("x", "10"), ("y", "1.5"), ("z", "2"), ("w", "1.25")]:
            c.add_cue(cid, n)
        self.assertEqual(c.order(), ["w", "y", "z", "x"])
        c.renumber("x", "0.5")
        self.assertEqual(c.order(), ["x", "w", "y", "z"])
        self.assertEqual(c.number("x"), "0.5")

    def test_rejections_leave_state(self):
        c = basic()
        before = c.dumps()
        for args in [("a", "9"), ("n", "1"), ("n", "1.0"), ("n", "x"), ("n", 2),
                     ("n", "-1"), ("", "9"), ("n", "9", {A: 65536}),
                     ("n", "9", {A: True}), ("n", "9", {("", "d"): 1})]:
            with self.subTest(args=args), self.assertRaises(ValueError):
                c.add_cue(*args)
        with self.assertRaises(ValueError):
            c.renumber("a", "2")
        with self.assertRaises(ValueError):
            c.set_value("a", "f1", "dim", -1)
        self.assertEqual(c.dumps(), before)

    def test_block_stops_earlier_edits(self):
        c = basic()
        c.make_block("c")
        self.assertEqual(c.state_at("c"), {A: (300, "c")})
        c.set_value("a", "f1", "dim", 999)
        c.set_value("a", "f2", "dim", 5)
        self.assertEqual(c.state_at("b"),
                         {A: (300, "b"), B: (200, "a"), ("f2", "dim"): (5, "a")})
        self.assertEqual(c.state_at("c"), {A: (300, "c")})

    def test_cue_only_restores_previous_value(self):
        d = CueList()
        d.add_cue("a", "1", {A: 10})
        d.add_cue("b", "2")
        d.add_cue("c", "3")
        d.set_value("b", "f1", "dim", 20, cue_only=True)
        self.assertEqual(d.state_at("b"), {A: (20, "b")})
        self.assertEqual(d.state_at("c"), {A: (10, "c")})

    def test_cue_only_restores_release_and_keeps_explicit_next(self):
        d = CueList()
        d.add_cue("a", "1")
        d.add_cue("b", "2")
        d.add_cue("c", "3", {A: 30})
        d.set_value("a", "f1", "dim", 5, cue_only=True)
        d.set_value("b", "f1", "pan", 6, cue_only=True)
        self.assertEqual(d.state_at("a"), {A: (5, "a")})
        self.assertEqual(d.state_at("b"), {B: (6, "b")})  # dim restored to released
        self.assertEqual(d.state_at("c"), {A: (30, "c")})

    def test_goto_equals_stepping(self):
        c = basic()
        c.add_cue("d", "2.5", {A: 1, ("f2", "dim"): 2})
        c.make_block("d")
        c.add_cue("e", "4", {A: RELEASE})
        state = {}
        for cid in c.order():
            state = c.step(state, cid)
            self.assertEqual(state, c.state_at(cid))
        self.assertEqual(c.state_at("e"), {("f2", "dim"): (2, "d")})

    def test_json_round_trip(self):
        c = basic()
        c.make_block("b")
        text = c.dumps()
        self.assertEqual(CueList.loads(text).dumps(), text)
        self.assertEqual(
            text,
            '[{"block":false,"changes":[{"attribute":"dim","fixture":"f1","value":100},'
            '{"attribute":"pan","fixture":"f1","value":200}],"id":"a","number":"1"},'
            '{"block":true,"changes":[{"attribute":"dim","fixture":"f1","value":300},'
            '{"attribute":"pan","fixture":"f1","value":200}],"id":"b","number":"2"},'
            '{"block":false,"changes":[{"attribute":"pan","fixture":"f1","value":null}],'
            '"id":"c","number":"3"}]')

    def test_json_rejects_duplicates(self):
        row = '{"block":false,"changes":[],"id":"%s","number":"%s"}'
        for rows in [(("a", "1"), ("a", "2")), (("a", "1"), ("b", "1.0"))]:
            text = "[" + ",".join(row % r for r in rows) + "]"
            with self.assertRaises(ValueError):
                CueList.loads(text)

    def test_cue_only_keeps_value_already_tracking_onward(self):
        for block in (False, True):
            with self.subTest(block=block):
                c = CueList()
                c.add_cue("a", "1", {A: 10})
                c.add_cue("b", "2", {A: 50})
                c.add_cue("c", "3")
                if block:
                    c.make_block("b")
                c.set_value("b", "f1", "dim", 20, cue_only=True)
                c.set_value("b", "f1", "dim", 25, cue_only=True)
                self.assertEqual(c.state_at("b"), {A: (25, "b")})
                self.assertEqual(c.state_at("c"), {A: (50, "c")})

    def test_json_rejects_duplicate_changes(self):
        change = '{"attribute":"dim","fixture":"f1","value":%d}'
        with self.assertRaises(ValueError):
            CueList.loads('[{"block":false,"changes":[' + change % 1 + "," + change % 2
                          + '],"id":"a","number":"1"}]')

    def test_timing_and_follow(self):
        c = basic()
        self.assertIsNone(c.timing("a"))
        self.assertNotIn("timing", c.dumps())
        c.set_timing("a", {"up_us": 1, "down_us": 2})
        c.set_follow("a", 3)
        c.timing("a")["up_us"] = 9  # a copy
        self.assertEqual(c.timing("a"), {"up_us": 1, "down_us": 2,
                                         "delay_us": 0, "curve": "linear"})
        for bad in ({"up_us": 1, "down_us": -1}, {"up_us": 1, "down_us": 1.5}, 5):
            with self.assertRaises(ValueError):
                c.set_timing("a", bad)
        with self.assertRaises(ValueError):
            c.set_follow("a", -1)
        again = CueList.loads(c.dumps())
        self.assertEqual(again.timing("a"), c.timing("a"))
        self.assertEqual((again.follow_us("a"), again.follow_us("b")), (3, None))
        c.set_timing("a", None)
        c.set_follow("a", None)
        self.assertEqual(c.dumps(), basic().dumps())

    def test_own_times(self):
        c = basic()
        c.set_own_time("a", "colour", {"up_us": 1, "down_us": 2})
        c.own_times("a")["colour"]["up_us"] = 9  # a copy
        self.assertEqual(c.own_times("a")["colour"]["up_us"], 1)
        self.assertEqual(c.own_times("b"), {})
        for name, bad in (("", None), ("pan", {"up_us": -1, "down_us": 1}), ("pan", 5)):
            with self.assertRaises(ValueError):
                c.set_own_time("a", name, bad)
        self.assertEqual(CueList.loads(c.dumps()).own_times("a"), c.own_times("a"))
        c.set_own_time("a", "colour", None)
        self.assertEqual(c.dumps(), basic().dumps())

    def test_shifts(self):
        c = basic()
        for direction, want in (("start", [0, 33, 66, 100]), ("reverse", [100, 66, 33, 0]),
                                ("middle", [100, 0, 0, 100]), ("ends", [0, 100, 100, 0])):
            shift = {"from": direction, "units": ["p", "q", "r", "s"], "us": 100}
            self.assertEqual(list(delays(shift).values()), want)
        self.assertEqual(delays(dict(shift, units=["p"])), {"p": 0})
        self.assertEqual(delays(dict(shift, units=["p", "q"])), {"p": 0, "q": 0})
        c.set_shift("a", "all", shift)
        c.shifts("a")["all"]["units"].append("x")  # a copy
        c.set_mib("a", True)
        self.assertEqual(c.shifts("a"), {"all": shift})
        again = CueList.loads(c.dumps())
        self.assertEqual((again.shifts("a"), again.mib("a"), again.mib("b")),
                         ({"all": shift}, True, False))
        for bad in (dict(shift, units=["p", "p"]), dict(shift, us=-1),
                    dict(shift, units="pq"), {**shift, "from": "x"}, 5):
            with self.assertRaises(ValueError):
                c.set_shift("a", "all", bad)
        with self.assertRaises(ValueError):
            c.set_mib("a", 1)
        with self.assertRaises(ValueError):
            c.set_assert("a", 1)
        c.set_assert("a", True)
        again = CueList.loads(c.dumps())
        self.assertEqual((again.asserts("a"), again.asserts("b")), (True, False))
        c.set_assert("a", False)
        c.set_shift("a", "all", None)
        c.set_mib("a", False)
        self.assertEqual(c.dumps(), basic().dumps())

    def test_links_follow_a_preset(self):
        c = basic()
        c.link("a", *A, "p")
        c.link("b", *A, "p")
        c.set_value("b", *A, 5)  # a recorded value is no longer linked
        self.assertEqual(c.update_links("p", {A: 7}), 1)
        self.assertEqual(c.state_at("a")[A], (7, "a"))
        self.assertEqual(c.state_at("b")[A], (5, "b"))
        self.assertEqual(CueList.loads(c.dumps()).links("a"), {A: "p"})
        c.update_links("p", {})
        self.assertEqual((c.links("a"), c.state_at("a")[A][0]), ({}, 7))
        with self.assertRaises(ValueError):
            c.link("c", *B, "p")  # a release

    def test_delete_keeps_every_other_state(self):
        def looks(c, ids):
            return {i: {k: v for k, (v, _s) in c.state_at(i).items()} for i in ids}
        for block in (None, "a", "b", "c"):
            for gone in "abc":
                c = basic()
                if block:
                    c.make_block(block)
                rest = [i for i in "abc" if i != gone]
                before = looks(c, rest)
                c.delete_cue(gone)
                self.assertEqual(looks(c, rest), before, (block, gone))


if __name__ == "__main__":
    unittest.main()
