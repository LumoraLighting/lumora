"""Distributed post-processing cache: no sockets or physical output."""
import dataclasses
import unittest
from unittest.mock import patch

from plugins.pixelmap import pixelmap as p
from test_pixelmap import RIG, config


class Coordinator:
    def __init__(self, count):
        self.rows = [[.1, .2, .3, .4] for _ in range(count)]
        self.calls = 0

    def compose(self, *_):
        self.calls += 1
        return self.rows


class RenderDeltaTests(unittest.TestCase):
    def setUp(self):
        self.plan = p.make_plan(config(), RIG)
        self.worker = Coordinator(len(self.plan.pixels))
        self.cache = p.RenderDeltaCache()

    def render(self, plan=None, places=None):
        return p.render(plan or self.plan, 0, places=places, coordinator=self.worker,
                        cache=self.cache)

    def test_exact_parity_sparse_and_mutable_inputs(self):
        reference = p.render(self.plan, 0, coordinator=self.worker)
        self.assertEqual(self.render(), reference)
        with patch.object(p, "finish_pixel", wraps=p.finish_pixel) as finish:
            values, preview = self.render()
            self.assertEqual(finish.call_count, 0)
            values.clear()
            preview[0].clear()
            self.assertEqual(self.render(), reference)
            self.worker.rows[0][0] = .8
            result = self.render()
            self.assertEqual(finish.call_count, 1)
        self.assertEqual(result, p.render(self.plan, 0, coordinator=self.worker))
        self.assertEqual(self.worker.calls, 6)

    def test_new_plan_and_tracking_position_invalidate(self):
        self.render()
        new_pixel = dataclasses.replace(self.plan.pixels[0], follow=((0., 0., 0.), 1.))
        plan = dataclasses.replace(self.plan, pixels=(new_pixel, *self.plan.pixels[1:]))
        with patch.object(p, "finish_pixel", wraps=p.finish_pixel) as finish:
            self.render(plan)
            self.assertEqual(finish.call_count, len(plan.pixels))
            finish.reset_mock()
            places = {new_pixel.unit: (.2, .1, 0.)}
            result = self.render(plan, places)
            self.assertEqual(finish.call_count, 1)
        self.assertEqual(result, p.render(plan, 0, places=places, coordinator=self.worker))
        self.cache.clear()
        self.assertEqual(self.cache.entries, ())

    def test_dense_bypass_and_rebuild_after_stability(self):
        self.render()
        for row in self.worker.rows:
            row[0] = .9
        result = self.render()
        self.assertEqual(self.cache.entries, ())
        self.assertEqual(result, p.render(self.plan, 0, coordinator=self.worker))
        self.assertEqual(self.render(), result)
        self.assertEqual(len(self.cache.entries), len(self.plan.pixels))
        with patch.object(p, "finish_pixel", wraps=p.finish_pixel) as finish:
            self.assertEqual(self.render(), result)
            self.assertEqual(finish.call_count, 0)

    def test_bad_worker_result_is_not_hidden_by_cache(self):
        self.render()
        old = self.cache.entries
        self.worker.rows[0][0] = float("nan")
        with self.assertRaises(ValueError):
            self.render()
        self.assertIs(self.cache.entries, old)
        self.worker.rows = self.worker.rows[:-1]
        with self.assertRaises(ValueError):
            self.render()
        self.assertEqual(self.worker.calls, 3)


if __name__ == "__main__":
    unittest.main()
