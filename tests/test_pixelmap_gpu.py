"""GPU routing, timeout and optional real compute tests. No engine or DMX."""
import math
import os
import threading
import unittest

from plugins.pixelmap.gpu import Compositor, Worker
from plugins.pixelmap.pixelmap import Session, gpu_rows, make_plan, position, render


def rig_and_mapping(count=6):
    rig = [{"number": 1, "id": "strip", "kind": "LED", "attributes":
            [f"{c}.{i}" for i in range(1, count+1) for c in ("red", "green", "blue", "white")]}]
    mapping = {"renderer": "gpu", "strips": [{"targets": [{"id": "strip", "first": 1, "count": count}],
                                               "columns": min(count, 7)}],
               "layers": [{"kind": "gradient", "a": [.15, .2, .3, .1], "b": [.6, .3, .1, .2]},
                          {"kind": "checker", "a": [.5, .2, .1, .1], "b": [.2, .4, .1, .2],
                           "scale": 4, "blend": "add", "opacity": .3},
                          {"kind": "band", "a": [.3, .7, .1, 0], "b": [.6, .5, .4, .8],
                           "blend": "multiply", "opacity": .6, "axis": "y", "speed": -.3},
                          {"kind": "solid", "a": [.7, .1, .4, .2], "blend": "max", "opacity": .4,
                           "mask": {"min": [0, 0, 0], "max": [.5, 1, 1], "travel": [.3, 0, 0], "period": 2}}],
               "types": {"LED": {"gamma": 2, "max_sum": .6}}}
    return rig, mapping


class FakeGPU:
    def __init__(self):
        self.configured = 0
        self.fail = False
        self.invalid = False

    def configure(self, layers, count):
        self.count = count
        self.configured += 1

    def compose(self, rows):
        if self.fail:
            raise RuntimeError("device lost")
        return [(math.nan if self.invalid else .2, .3, .4, .1)] * self.count

    def close(self):
        pass


class GPUSessionTests(unittest.TestCase):
    def test_cpu_default_no_device_and_invalid_selection(self):
        rig, mapping = rig_and_mapping()
        mapping.pop("renderer")
        def never():
            self.fail("CPU must not instantiate the device")
        session = Session(gpu_factory=never)
        _, _, status = session.step({"mapping": mapping}, rig, 0)
        self.assertEqual(status["renderer"], {"requested": "cpu", "effective": "cpu", "reason": None, "pending": False})
        mapping["renderer"] = "bad"
        _, _, status = session.step({"mapping": mapping}, rig, 0)
        self.assertIsNotNone(status["error"])

    def test_gpu_fallback_requires_new_arm_on_failure_or_invalid_output(self):
        rig, mapping = rig_and_mapping()
        for fault in ("fail", "invalid"):
            backend = FakeGPU()
            session = Session(gpu_factory=lambda: backend)
            settings = {"mapping": mapping}
            _, _, status = session.step(settings, rig, 0)
            self.assertEqual(status["renderer"]["effective"], "gpu")
            settings["_session_arm"] = status["arm"]
            _, values, status = session.step(settings, rig, 0)
            self.assertTrue(status["armed"])
            self.assertNotEqual(values, render(make_plan(mapping, rig), 0)[0])
            session.accepted(values)
            setattr(backend, fault, True)
            msg, values, status = session.step(settings, rig, .1)
            self.assertEqual(status["renderer"]["effective"], "cpu")
            self.assertIn("released", status["renderer"]["reason"])
            self.assertFalse(status["armed"])
            self.assertFalse(values)
            self.assertEqual(len(msg["Set"]["gone"]), 24)
            self.assertNotEqual(settings["_session_arm"], status["arm"])
            session.accepted(values)
            _, _, stale = session.step(settings, rig, .2)
            self.assertFalse(stale["armed"])
            settings["_session_arm"] = stale["arm"]
            _, values, status = session.step(settings, rig, .3)
            self.assertTrue(status["armed"])
            self.assertEqual(values, render(make_plan(mapping, rig), .3)[0])
            self.assertEqual(backend.configured, 1)
            session.close()

    def test_configure_gpu_only_after_releasing_previous_mapping(self):
        rig, mapping = rig_and_mapping()
        backend = FakeGPU()
        session = Session(gpu_factory=lambda: backend)
        settings = {"mapping": {**mapping, "renderer": "cpu"}}
        _, _, status = session.step(settings, rig, 0)
        settings["_session_arm"] = status["arm"]
        _, values, _ = session.step(settings, rig, 0)
        session.accepted(values)
        settings["mapping"] = mapping
        msg, values, status = session.step(settings, rig, 0)
        self.assertEqual(backend.configured, 0)
        self.assertTrue(status["renderer"]["pending"])
        self.assertEqual(len(msg["Set"]["gone"]), 24)
        self.assertEqual(values, {})
        settings["_session_arm"] = status["arm"]
        _, values, status = session.step(settings, rig, 0)
        self.assertEqual(backend.configured, 0)
        self.assertFalse(status["armed"])
        session.accepted(values)
        _, _, status = session.step(settings, rig, .05)
        self.assertEqual(backend.configured, 1)
        self.assertEqual(status["renderer"]["effective"], "gpu")
        self.assertFalse(status["armed"])
        self.assertFalse(status["renderer"]["pending"])

    def test_unavailable_and_unsupported_use_cpu(self):
        rig, mapping = rig_and_mapping()
        def unavailable():
            raise ImportError("no wgpu")
        session = Session(gpu_factory=unavailable)
        _, _, status = session.step({"mapping": mapping}, rig, 0)
        self.assertEqual(status["renderer"]["effective"], "cpu")
        self.assertIn("unavailable", status["renderer"]["reason"])
        self.assertIsNone(status["error"])
        for edit in ({"layers": [{"kind": "stream"}]}, {"types": {"LED": {"gamma": .1}}}):
            backend = FakeGPU()
            session = Session(gpu_factory=lambda: backend)
            _, _, status = session.step({"mapping": {**mapping, **edit}}, rig, 0)
            self.assertEqual(status["renderer"]["effective"], "cpu")
            self.assertEqual(backend.configured, 0)
            self.assertTrue(status["renderer"]["reason"])

    def test_exact_discrete_choices_and_mask_edges(self):
        rig, mapping = rig_and_mapping()
        mapping["layers"] = [
            {"kind": "checker", "a": [0,0,0,0], "b": [1,1,1,1], "scale": 4},
            {"kind": "band", "a": [0,0,0,0], "b": [1,1,1,1], "width": .25, "speed": 0},
            {"kind": "solid", "a": [0,0,0,0], "mask": {"min": [.25,0,0], "max": [.5,1,1]}}]
        plan = make_plan(mapping, rig)
        coords = [((math.nextafter(.25, 0), 0, 0), True), ((.25, 0, 0), True),
                  ((.5, 0, 0), False), ((math.nextafter(.5, 1), 0, 0), True)]
        self.assertEqual([(enabled,bits) for _,enabled,bits in gpu_rows(plan, coords, 0)],
                         [(3,0),(7,3),(0,0),(3,2)])

    def test_worker_timeout_is_bounded_and_never_restarts(self):
        release = threading.Event()
        closed = threading.Event()
        class Stall:
            def __init__(self, *_):
                pass
            def compose(self, _):
                release.wait(5)
                return []
            def close(self):
                closed.set()
        worker = Worker(factory=Stall, frame_timeout=.01)
        try:
            worker.configure([], 1)
            with self.assertRaises(TimeoutError):
                worker.compose([])
            self.assertTrue(worker.failed)
            with self.assertRaises(RuntimeError):
                worker.configure([], 1)
        finally:
            release.set()
            worker.thread.join(1)
        self.assertTrue(closed.is_set())
        self.assertFalse(worker.thread.is_alive())


@unittest.skipUnless(os.environ.get("LUMORA_TEST_GPU") == "1", "requires explicit WebGPU test adapter")
class RealGPUComputeTests(unittest.TestCase):
    def test_procedural_pipeline_full_capacity_and_cpu_parity(self):
        rig, mapping = rig_and_mapping(512)
        # Exercise all 16 layers, partial workgroups in a separate case, and
        # precision-sensitive boundaries. No physical fixtures involved.
        mapping["layers"] *= 4
        for count in (512, 65):
            mapping["strips"][0]["targets"][0]["count"] = count
            plan = make_plan(mapping, rig)
            backend = Compositor(plan.layers, len(plan.pixels))
            try:
                for seconds in (0., .123, 1., -3., 1e9):
                    expected, expected_preview = render(plan, seconds)
                    actual, actual_preview = render(plan, seconds, compositor=backend)
                    self.assertEqual(actual.keys(), expected.keys())
                    self.assertLessEqual(max(abs(actual[k]-expected[k]) for k in actual), 2)
                    self.assertEqual([x[:3] for x in actual_preview], [x[:3] for x in expected_preview])
                    self.assertTrue(all(abs(a-b)<=1 for x,y in zip(actual_preview, expected_preview)
                                        for a,b in zip(x[3:],y[3:])))
            finally:
                backend.close()

    def test_follow_and_spectra_keep_cpu_encoding(self):
        rig = [{"id":"rgb", "number":1, "kind":"RGB", "attributes":["cyan","magenta","yellow","amber","pan"],
                "inverted":["cyan","magenta","yellow"]}]
        mapping = {"strips":[{"targets":[{"id":"rgb"}],"follow":{"center":[0,0,0],"span":2}}],
                   "layers":[{"kind":"gradient", "a":[.1,.2,.3,.2], "b":[.8,.1,.4,.1]}],
                   "types":{"RGB":{"gamma":1.4,"max_sum":.5,"spectra":{"revision":1,"reached":[True]*3,
                       "matrix":{"cyan":[1,0,0],"magenta":[0,1,0],"yellow":[0,0,1],"amber":[.3,.3,0]}}}}}
        plan = make_plan(mapping, rig)
        backend = Compositor(plan.layers, 1)
        try:
            for places in ({}, {"rgb":[-1,0,0]}, {"rgb":[1,0,0]}, {"rgb":[1.01,0,0]}):
                expected, _ = render(plan, 0, places=places)
                actual, _ = render(plan, 0, places=places, compositor=backend)
                self.assertEqual(actual.keys(), expected.keys())
                self.assertLessEqual(max(abs(actual[k]-expected[k]) for k in actual), 2)
                self.assertNotIn(("rgb","pan"), actual)
        finally:
            backend.close()
