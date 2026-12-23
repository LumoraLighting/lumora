import os, sys, unittest
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from lumora.fade import fade_value, Fade


class FadeValue(unittest.TestCase):
    def test_linear_literal(self):
        f = lambda e: fade_value(0, 1000, e, 0, 1000000, 1000000)
        self.assertEqual([f(e) for e in (0, 1, 250000, 500000, 999999, 1000000, 2000000)],
                         [0, 0, 250, 500, 1000, 1000, 1000])

    def test_curves_literal(self):
        args = lambda c, e: fade_value(0, 1000, e, 0, 1000, 1000, c)
        self.assertEqual([args("ease-in", e) for e in (0, 250, 500, 750, 1000)], [0, 63, 250, 563, 1000])
        self.assertEqual([args("ease-out", e) for e in (0, 250, 500, 750, 1000)], [0, 438, 750, 938, 1000])
        self.assertEqual([args("ease-in-out", e) for e in (0, 250, 500, 750, 1000)], [0, 125, 500, 875, 1000])
        self.assertEqual([args("snap", e) for e in (0, 999, 1000)], [0, 0, 1000])

    def test_delay_and_down(self):
        self.assertEqual(fade_value(65535, 0, 99, 100, 5, 1000), 65535)
        self.assertEqual(fade_value(65535, 0, 600, 100, 5, 1000), 32767)  # 32767.5 step rounds up, applied downward
        self.assertEqual(fade_value(65535, 0, 1100, 100, 5, 1000), 0)

    def test_up_down_durations_separate(self):
        self.assertEqual(fade_value(0, 100, 5, 0, 10, 1000), 50)
        self.assertEqual(fade_value(100, 0, 5, 0, 10, 1000), 99)

    def test_zero_duration_is_snap(self):
        self.assertEqual(fade_value(10, 20, 0, 0, 0, 0), 20)
        self.assertEqual(fade_value(10, 20, 4, 5, 0, 0), 10)
        self.assertEqual(fade_value(10, 20, 5, 5, 0, 0), 20)

    def test_bounded_and_monotonic(self):
        for c in ("linear", "ease-in", "ease-out", "ease-in-out"):
            prev = 100
            for e in range(0, 1001, 7):
                v = fade_value(100, 60000, e, 0, 1000, 1000, c)
                self.assertTrue(prev <= v <= 60000)
                prev = v

    def test_invalid_input(self):
        for bad in ((-1, 5, 0), (0, 65536, 0)):
            with self.assertRaises(ValueError):
                fade_value(*bad)
        with self.assertRaises(ValueError):
            fade_value(0, 5, 0, curve="bogus")
        with self.assertRaises(TypeError):
            fade_value(0, 5.0, 0)


class Retarget(unittest.TestCase):
    def test_no_jump(self):
        f = Fade(0, 1000, 0, 0, 1000, 1000)
        self.assertEqual(f.value_at(400), 400)
        g = f.retarget(400, 0, 0, 1000, 1000)
        self.assertEqual(g.value_at(400), 400)
        self.assertEqual(g.value_at(900), 200)
        self.assertEqual(g.value_at(1400), 0)

    def test_rejected_retarget_leaves_state(self):
        f = Fade(0, 1000, 0, 0, 1000, 1000)
        with self.assertRaises(ValueError):
            f.retarget(400, 70000)
        with self.assertRaises(AttributeError):
            f.end = 5
        self.assertEqual((f.start, f.end, f.value_at(500)), (0, 1000, 500))


if __name__ == "__main__":
    unittest.main()
