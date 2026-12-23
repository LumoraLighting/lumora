import os, sys, unittest
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from lumora.cues import CueList
from lumora.merge import Merger
from lumora.patch import Patch
from lumora.profile import Profile, render_frames

# 6 channels: dim 16-bit (1 + fine 5), pan 16-bit (2 + fine 4), shutter 8-bit (3)
ROWS = [("dim", 1, 5, 0), ("pan", 2, 4, 0x8000), ("shutter", 3, None, 0x1200)]


def prof(channels=6, rows=ROWS):
    return Profile("Acme", "Synth", "Mode A", channels, rows)


def setup():
    patch = Patch()
    patch.add("f1", 1, 10, 6)
    patch.add("f2", 2, 1, 6)
    return patch, {"f1": prof(), "f2": prof()}


class Validation(unittest.TestCase):
    def bad(self, **kw):
        rows = kw.pop("rows")
        with self.assertRaises(ValueError):
            prof(rows=rows, **kw)

    def test_rejects(self):
        self.bad(rows=[("a", 7, None, 0)])
        self.bad(rows=[("a", 0, None, 0)])
        self.bad(rows=[("a", 1, 7, 0)])
        self.bad(rows=[("a", 1, None, 0), ("b", 1, None, 0)])
        self.bad(rows=[("a", 1, 2, 0), ("b", 2, None, 0)])
        self.bad(rows=[("a", 1, 1, 0)])
        self.bad(rows=[("a", 1, None, 0), ("a", 2, None, 0)])
        self.bad(rows=[("a", 1, None, 65536)])
        self.bad(rows=[("a", True, None, 0)])

    def test_json_round_trip_and_rejects(self):
        p = prof()
        text = p.dumps()
        self.assertEqual(
            text,
            '{"attributes":[{"coarse":1,"default":0,"fine":5,"name":"dim"},'
            '{"coarse":2,"default":32768,"fine":4,"name":"pan"},'
            '{"coarse":3,"default":4608,"fine":null,"name":"shutter"}],'
            '"channels":6,"manufacturer":"Acme","mode":"Mode A","model":"Synth"}')
        self.assertEqual(Profile.loads(text).dumps(), text)
        dup = text.replace('"name":"pan"', '"name":"dim"')
        with self.assertRaises(ValueError):
            Profile.loads(dup)
        clash = text.replace('"coarse":3', '"coarse":1')
        with self.assertRaises(ValueError):
            Profile.loads(clash)


class Transitions(unittest.TestCase):
    ROWS = [("a", 1, None, 0), ("b", 2, None, 0, "snap"),
            ("c", 3, None, 0x0A00, "locked")]

    def test_round_trip_and_rejects(self):
        p = prof(rows=self.ROWS)
        again = Profile.loads(p.dumps())
        self.assertEqual([again.transition(n) for n in "abc"],
                         ["fade", "snap", "locked"])
        self.assertEqual(again.dumps(), p.dumps())
        self.assertNotIn("fade", p.dumps())
        self.assertEqual(p.attributes()[1], ("b", 2, None, 0))
        with self.assertRaises(ValueError):
            prof(rows=[("a", 1, None, 0, "jump")])

    def test_locked_always_renders_its_default(self):
        patch = Patch()
        patch.add("f1", 1, 1, 6)
        profiles = {"f1": prof(rows=self.ROWS)}
        self.assertEqual(render_frames(patch, profiles, {})[1][2], 0x0A)
        with self.assertRaises(ValueError):
            render_frames(patch, profiles, {("f1", "c"): 0x0A00})


class Render(unittest.TestCase):
    def test_literal_bytes_two_universes(self):
        patch, profiles = setup()
        frames = render_frames(patch, profiles, {
            ("f1", "dim"): 0xABCD, ("f1", "shutter"): 0xFFFF,
            ("f2", "pan"): 0x1234})
        self.assertEqual(sorted(frames), [1, 2])
        e1 = bytearray(512)
        e1[9:15] = bytes([0xAB, 0x80, 0xFF, 0x00, 0xCD, 0x00])
        e2 = bytearray(512)
        e2[0:6] = bytes([0x00, 0x12, 0x12, 0x34, 0x00, 0x00])
        self.assertEqual(frames[1], bytes(e1))
        self.assertEqual(frames[2], bytes(e2))

    def test_errors_leave_inputs_unchanged(self):
        patch, profiles = setup()
        before = patch.dumps()
        for values in ({("zz", "dim"): 1}, {("f1", "nope"): 1},
                       {("f1", "dim"): 70000}):
            with self.assertRaises(ValueError):
                render_frames(patch, profiles, values)
        with self.assertRaises(ValueError):
            render_frames(patch, {"f1": prof()}, {})
        with self.assertRaises(ValueError):
            render_frames(patch, dict(profiles, f2=prof(7, ROWS)), {})
        with self.assertRaises(ValueError):
            render_frames(patch, dict(profiles, zz=prof()), {})
        self.assertEqual(patch.dumps(), before)

    def test_cuelist_through_merger_to_frames(self):
        cues = CueList()
        cues.add_cue("c1", "1", {("f1", "dim"): 0x4000, ("f2", "dim"): 0x2000})
        cues.add_cue("c2", "2", {("f1", "dim"): 0x8000})
        state = cues.state_at("c2")
        m = Merger()
        m.add_source("pb", 1)
        for (f, a), (v, _src) in state.items():
            m.set_value("pb", f, a, v)
        m.set_programmer("f1", "shutter", 0x0500)
        values = {k: v for k, (v, _s) in m.resolve().items()}
        patch, profiles = setup()
        frames = render_frames(patch, profiles, values)
        self.assertEqual(frames[1][9:15], bytes([0x80, 0x80, 0x05, 0x00, 0x00, 0x00]))
        self.assertEqual(frames[2][0:6], bytes([0x20, 0x80, 0x12, 0x00, 0x00, 0x00]))


if __name__ == "__main__":
    unittest.main()
