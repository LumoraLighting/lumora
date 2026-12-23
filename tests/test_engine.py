import os, sys, unittest
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from lumora.patch import Patch
from lumora.engine import compute_frames


def build(order=None):
    # 24 synthetic fixtures, 2 channels each: 12 in universe 1, 12 in universe 2.
    rows = [("fx%02d" % i, 1 + i // 12, 1 + 2 * (i % 12), 2) for i in range(24)]
    p = Patch()
    for r in (order or rows):
        p.add(*r)
    return p, rows


class Engine(unittest.TestCase):
    def test_24_fixtures_two_universes_literal(self):
        p, rows = build()
        vals = {r[0]: [(i + 1) * 2730] for i, r in enumerate(rows)}
        frames = compute_frames(p, vals)
        self.assertEqual(sorted(frames), [1, 2])
        # literal expected bytes: (i+1)*2730 as big-endian pairs
        u1 = bytes.fromhex("0aaa 1554 1ffe 2aa8 3552 3ffc 4aa6 5550 5ffa 6aa4 754e 7ff8".replace(" ", ""))
        u2 = bytes.fromhex("8aa2 954c 9ff6 aaa0 b54a bff4 ca9e d548 dff2 ea9c f546 fff0".replace(" ", ""))
        self.assertEqual(frames[1], u1 + bytes(512 - 24))
        self.assertEqual(frames[2], u2 + bytes(512 - 24))

    def test_last_channel_pair(self):
        p = Patch()
        p.add("a", 1, 511, 2)
        p.add("b", 3, 1, 4)
        frames = compute_frames(p, {"a": [0xABCD]})
        self.assertEqual(frames[1], bytes(510) + b"\xab\xcd")
        self.assertEqual(frames[3], bytes(512))  # patched, no values

    def test_multi_value_and_unused_channels(self):
        p = Patch()
        p.add("a", 1, 10, 5)
        f = compute_frames(p, {"a": [0x0102, 0xFFFE]})[1]
        self.assertEqual(f[9:15], b"\x01\x02\xff\xfe\x00\x00")
        self.assertEqual(f[:9] + f[15:], bytes(506))

    def test_order_independent(self):
        p, rows = build()
        p2, _ = build(rows[::-1])
        vals = {r[0]: [i * 2000] for i, r in enumerate(rows)}
        a = compute_frames(p, vals)
        b = compute_frames(p2, dict(reversed(list(vals.items()))))
        self.assertEqual(a, b)
        self.assertEqual(list(a), list(b))

    def test_rejections(self):
        p = Patch()
        p.add("a", 1, 1, 3)
        for vals in [{"zz": [1]}, {"a": [65536]}, {"a": [-1]}, {"a": [1, 2]},
                     {"a": [True]}, {"a": [1.0]}, {"a": 5}]:
            with self.subTest(vals=vals), self.assertRaises(ValueError):
                compute_frames(p, vals)

    def test_empty(self):
        self.assertEqual(compute_frames(Patch(), {}), {})


if __name__ == "__main__":
    unittest.main()
