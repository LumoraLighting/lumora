"""GPU routing, timeout and optional real compute tests. No engine or DMX."""
import math
import base64
import copy
import os
import threading
import unittest

from plugins.pixelmap.gpu import Compositor, Worker
from plugins.pixelmap.pixelmap import Session, gpu_rows, gpu_media_rows, make_plan, position, render, MAX_PIXELS, MAX_PREVIEW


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


def raster_layer(w, h, raw, **settings):
    return {"kind":"raster", "raster":{"width":w, "height":h, "rgba":base64.b64encode(raw).decode()}, **settings}


def frame(token, seq, w, h, raw):
    return {"token":token,"publisher":"a"*32,"seq":seq,
            "raster":{"width":w,"height":h,"rgba":base64.b64encode(raw).decode()}}


class FakeGPU:
    def __init__(self):
        self.configured = 0
        self.fail = False
        self.invalid = False

    def configure(self, layers, count):
        self.count = count
        self.configured += 1

    def compose(self, rows, *media):
        self.last_media = media
        if self.fail:
            raise RuntimeError("device lost")
        return [(math.nan if self.invalid else .2, .3, .4, .1)] * self.count

    def close(self):
        pass


class GPUSessionTests(unittest.TestCase):
    def test_shader_permission_and_timeout_release(self):
        from unittest.mock import patch
        rig,mapping = rig_and_mapping(1)
        mapping["layers"] = [{"kind":"shader","expression":"vec4f(place, time)"}]
        settings = {"mapping":mapping}
        session = Session()
        with patch("plugins.pixelmap.gpu.shader.Worker") as worker:
            state = session.step(settings,rig,0)[2]
            worker.assert_not_called()
            self.assertTrue(state["shader"])
            settings["_session_shader"] = state["shader"]
            worker.return_value.compose.return_value = [(1.,0.,0.,0.)]
            state = session.step(settings,rig,.1)[2]
            settings["_session_arm"] = state["arm"]
            session.accepted(session.step(settings,rig,.2)[1])
            self.assertTrue(session.held)
            worker.return_value.compose.side_effect = TimeoutError()
            change,wanted,state = session.step(settings,rig,.3)
            self.assertFalse(wanted)
            self.assertTrue(change["Set"]["gone"])
            self.assertNotEqual(state["shader"],settings["_session_shader"])
            worker.return_value.close.assert_called_once()
            for expression in ("loop {}", "while(true){}", "textureLoad(x)", "vec4f("):
                mapping["layers"][0]["expression"] = expression
                with self.assertRaises(ValueError):
                    make_plan(mapping,rig)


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
        for edit in ({"types": {"LED": {"gamma": .1}}},):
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

    def test_media_rows_exact_boundaries_missing_source_and_linear_flag(self):
        rig, mapping = rig_and_mapping()
        mapping["layers"] = [raster_layer(2, 2, bytes(range(16))), {"kind": "stream"},
                             raster_layer(2, 2, bytes(range(16))), {"kind": "stream"}]
        plan = make_plan(mapping, rig)
        coordinates = [((math.nextafter(.5, 0), .5, 0), True), ((.5, .5, 0), True),
                       ((1, 0, 0), True), ((0, 1, 0), True), ((0, 0, 0), False),
                       ((0, math.nextafter(.5, 1), 0), True)]
        missing = gpu_media_rows(plan, coordinates, None)
        self.assertEqual([row for _,row in missing], [(2,0xffffffff,2,0xffffffff),
            (3,0xffffffff,3,0xffffffff), (3,0xffffffff,3,0xffffffff), (0,0xffffffff,0,0xffffffff),
            (0xffffffff,)*4, (0,0xffffffff,0,0xffffffff)])
        present = gpu_media_rows(plan, coordinates, (1,1,bytes([1,2,3,4])))
        self.assertEqual(present[1], (False,(3,0,3,0)))
        self.assertEqual(present[4], (False,(0xffffffff,)*4))

    def test_scaled_atomic_frame_preview_and_wire_rejection(self):
        rig, mapping = rig_and_mapping(MAX_PIXELS)
        mapping["renderer"] = "cpu"
        mapping["strips"][0]["columns"] = MAX_PIXELS
        session = Session()
        settings = {"mapping": mapping}
        _, _, status = session.step(settings, rig, 0)
        self.assertIsNone(status["error"])
        self.assertEqual(status["pixels"], MAX_PIXELS)
        self.assertEqual(len(status["preview"]), MAX_PREVIEW)
        self.assertEqual(status["preview"][0][0], 0)
        self.assertEqual(status["preview"][-1][0], 1)
        settings["_session_arm"] = status["arm"]
        msg, wanted, status = session.step(settings, rig, .1)
        self.assertTrue(status["armed"])
        self.assertEqual(len(wanted), 4096)
        self.assertEqual(len(msg["Set"]["values"]), 4096)
        session.accepted(wanted)
        # A long identifier can now use an atomic batch. Changing a mapping
        # still releases the previous frame and requires a fresh arm.
        large_rig = copy.deepcopy(rig)
        large_mapping = copy.deepcopy(mapping)
        large_rig[0]["id"] = "x"*160
        large_mapping["strips"][0]["targets"][0]["id"] = "x"*160
        msg, wanted, status = session.step({"mapping": large_mapping}, large_rig, .2)
        self.assertEqual(wanted, {})
        self.assertEqual(len(msg["Set"]["gone"]), 4096)
        self.assertIsNone(status["error"])
        self.assertFalse(status["armed"])
        session.accepted(wanted)
        # A truly oversized logical transaction is still refused entirely.
        large_rig[0]["id"] = "x"*512
        large_mapping["strips"][0]["targets"][0]["id"] = "x"*512
        _, wanted, status = session.step({"mapping": large_mapping}, large_rig, .3)
        self.assertFalse(wanted)
        self.assertIn("bounded atomic Set batch", status["error"])
        self.assertFalse(status["armed"])
        excessive = copy.deepcopy(mapping)
        excessive["strips"][0]["targets"][0]["count"] = MAX_PIXELS+1
        with self.assertRaises(ValueError):
            make_plan(excessive, rig)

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
    def test_named_planes_and_transforms(self):
        from plugins.pixelmap.pixelmap import atlas
        rig, mapping = rig_and_mapping(65)
        mapping["types"] = {}
        mapping.update(stream_input="multiple", layers=[
            {"kind":"stream","source":"left","picture":{"turn":90}},
            {"kind":"stream","source":"right","blend":"add","picture":{"move":[.2,0]}}])
        plan = make_plan(mapping,rig)
        backend = Compositor(plan.layers,len(plan.pixels))
        try:
            a = (2,1,bytes([255,0,0,255,0,255,0,255]))
            for b in ((1,1,bytes([0,0,255,255])),None):
                picture = atlas([a,b])
                self.assertEqual(render(plan,0,picture),render(plan,0,picture,compositor=backend))
        finally:
            backend.close()


    def test_procedural_pipeline_full_capacity_and_cpu_parity(self):
        rig, mapping = rig_and_mapping(MAX_PIXELS)
        # Exercise all 16 layers, partial workgroups in a separate case, and
        # precision-sensitive boundaries. No physical fixtures involved.
        mapping["layers"] *= 4
        for count in (MAX_PIXELS, 65):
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

    def test_shader_in_child_and_invalid_wgsl(self):
        rig,mapping = rig_and_mapping(1)
        mapping["types"] = {}
        for expression,valid in (("vec4f(values.x, time, tempo / 240.0, place.x)",True),("vec4f(1.0, 0.0)",False)):
            mapping["layers"] = [{"kind":"shader","expression":expression,"values":[1,0,0,0]}]
            session = Session()
            try:
                settings = {"mapping":mapping,"_look":{"tempo":12000}}
                state = session.step(settings,rig,0)[2]
                settings["_session_shader"] = state["shader"]
                state = session.step(settings,rig,.25)[2]
                if valid:
                    self.assertEqual(state["renderer"]["effective"],"gpu")
                    self.assertEqual(state["preview"][0][3:],[255,63,127])
                else:
                    self.assertFalse(state["armed"])
                    self.assertTrue(state["shader"])
            finally:
                session.close()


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

    def test_media_alpha_orientation_spectra_mixed_layers_and_stream_replacement(self):
        # Mix calibrated and ordinary RGBW at the same XY coordinates; the
        # GPU must linearise only calibrated fixture samples, then use CPU encoding.
        rig, mapping = rig_and_mapping(65)
        rig.append({"number":2,"id":"cal","kind":"CAL","attributes":["red","green","blue","white"]})
        mapping["strips"].append({"targets":[{"id":"cal"}],"points":[[.5,.5,0]]})
        mapping["types"]["CAL"] = {"spectra":{"revision":1,"reached":[True]*3,
            "matrix":{"red":[1,0,0],"green":[0,1,0],"blue":[0,0,1],"white":[.2,.2,.2]}}}
        raw = bytes([255,0,0,255, 0,255,0,128, 0,0,255,0, 128,64,32,192])
        mapping["layers"] += [raster_layer(2,2,raw,opacity=.7,blend="over"),
                              {"kind":"stream","opacity":.8,"blend":"add"},
                              raster_layer(1,1,bytes([155,100,200,180]),blend="multiply"),
                              {"kind":"stream","opacity":.5,"blend":"max"}]
        plan = make_plan(mapping, rig)
        backend = Compositor(plan.layers, len(plan.pixels))
        try:
            large = bytes(v for y in range(256) for x in range(256) for v in (x,y,(x+y)%256,(x*3+y*5)%256))
            streams = [None, (2,2,raw), (1,1,bytes([253,150,22,255])), None,
                       (16,16,bytes(range(256))*4), (256,256,large),
                       (2,1,bytes([0,0,0,0,255,255,255,255])), None]
            for i,source in enumerate(streams):
                expected, expected_preview = render(plan, i*.25, source)
                actual, actual_preview = render(plan, i*.25, source, compositor=backend)
                self.assertEqual(actual.keys(), expected.keys())
                self.assertLessEqual(max(abs(actual[k]-expected[k]) for k in actual), 2)
                self.assertTrue(all(abs(a-b)<=1 for x,y in zip(actual_preview, expected_preview)
                                    for a,b in zip(x[3:],y[3:])))
        finally:
            backend.close()

    def test_real_gpu_stream_lease_arm_expiry_and_recovery(self):
        rig, mapping = rig_and_mapping(6)
        mapping["types"] = {}
        mapping["layers"] = [{"kind":"stream"}]
        session = Session(gpu_factory=lambda: Worker(setup_timeout=15.,frame_timeout=3.))
        settings = {"mapping":mapping}
        try:
            _, _, status = session.step(settings, rig, 0)
            self.assertEqual(status["renderer"]["effective"], "gpu", status["renderer"])
            self.assertFalse(status["source"]["ready"])
            settings["_session_arm"] = status["arm"]
            _, wanted, status = session.step(settings, rig, .01)
            self.assertFalse(wanted)
            settings["_session_frame"] = frame(status["source"]["token"], 0, 1,1,bytes([0,255,0,255]))
            _, wanted, status = session.step(settings, rig, .1)
            self.assertFalse(wanted)
            self.assertTrue(status["source"]["ready"])
            settings["_session_arm"] = status["arm"]
            _, wanted, status = session.step(settings, rig, .2)
            self.assertTrue(status["armed"])
            self.assertEqual(wanted["strip","green.1"], 65535)
            session.accepted(wanted)
            settings["_session_frame"] = frame(status["source"]["token"], 1, 1,1,bytes([255,0,0,255]))
            _, wanted, status = session.step(settings, rig, .3)
            self.assertEqual(wanted["strip","red.1"], 65535)
            self.assertEqual(wanted["strip","green.1"], 0)
            session.accepted(wanted)
            msg, wanted, status = session.step(settings, rig, 1.6)
            self.assertEqual(status["renderer"]["effective"], "gpu")
            self.assertFalse(status["source"]["ready"])
            self.assertFalse(status["armed"])
            self.assertFalse(wanted)
            self.assertEqual(len(msg["Set"]["gone"]), 24)
            self.assertTrue(all(p[3:]==[0,0,0] for p in status["preview"]))
            session.accepted(wanted)
            settings["_session_frame"] = frame(status["source"]["token"], 0, 1,1,bytes([0,0,255,255]))
            _, wanted, status = session.step(settings, rig, 1.7)
            self.assertFalse(wanted)
            settings["_session_arm"] = status["arm"]
            _, wanted, status = session.step(settings, rig, 1.8)
            self.assertTrue(status["armed"])
            self.assertEqual(wanted["strip","blue.1"],65535)
        finally:
            session.close()
