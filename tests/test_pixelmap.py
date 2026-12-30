"""Pure Step 15 pixel tests. No engine connection or DMX."""
import base64
import copy
import json
import math
import unittest
from unittest.mock import patch

from plugins.pixelmap import pixelmap as p
from plugins.pixelmap.pixelmap import Session, make_plan, packet, render

RIG = [
    {"number": 10, "id": "strip", "kind": "LED", "attributes":
        [f"{c}.{i}" for i in range(1, 7) for c in ("red_led", "green_led", "blue_led", "white_led")]},
    {"number": 42, "id": "rgb", "attributes": ["red", "green", "blue", "dimmer", "pan"]},
    {"number": 43, "id": "moving", "attributes": ["pan", "tilt", "dimmer"]},
]


def config():
    return {"strips": [{"targets": [{"id": "strip", "first": 1, "count": 6}],
                        "columns": 3, "serpentine": True}],
            "layers": [{"kind": "gradient", "a": [1, 0, 0, 0], "b": [0, 0, 1, 0]}]}


class ZoneTests(unittest.TestCase):
    def test_moving_soft_edge_and_scenery(self):
        mapping = {"strips":[{"targets":[{"id":"strip","first":1,"count":3}]}],
                   "layers":[{"kind":"solid","a":[1,0,0,0]}],
                   "zones":[{"layer":1,"shape":"ball","size":[.75],"edge":.5,"target":"spot"}]}
        mapping["tracking_transform"] = {"zones":mapping.pop("zones")}
        for shape,size in [("ball",[.75]),("box",[.75,1,1])]:
            mapping["tracking_transform"]["zones"][0].update(shape=shape,size=size)
            plan = make_plan(mapping,RIG)
            _,left = render(plan,0,places={"spot":(0,0,0)})
            _,right = render(plan,0,places={"spot":(1,0,0)})
            self.assertEqual(left[0][3],right[2][3])
            self.assertEqual(left[2][3],0)
            self.assertGreater(left[1][3],0)
            self.assertLess(left[1][3],left[0][3])
        mapping.pop("tracking_transform")
        mapping["strips"][0]["scenery"] = {"target":"car","heading":"nose",
                                           "offsets":[[0,0,0],[.25,0,0],[.5,0,0]]}
        plan = make_plan(mapping,RIG)
        _,frame = render(plan,0,places={"car":(.2,.2,0),"nose":(.2,1,0)})
        self.assertEqual(frame[2][:3],[.2,.7,0.])

    def test_loss(self):
        from unittest.mock import Mock
        for mode in ("hold","fade","release"):
            receiver = Mock()
            session = Session(receiver=receiver)
            settings = {"mapping":{"strips":[{"targets":[{"id":"rgb"}]}],
                "layers":[{"kind":"solid","a":[1,0,0,0]}],"on_loss":mode,
                "tracking":{"spot":"1"},
                "zones":[{"layer":1,"shape":"ball","size":[2],"target":"spot"}]}}
            m = settings["mapping"]
            m["tracking_transform"] = {k:m.pop(k) for k in ("zones","on_loss")}
            status = session.step(settings,RIG,0)[2]
            token = status["tracking"]["token"]
            settings["_session_tracking"] = {"token":token,"port":9462}
            receiver.poll.return_value = [{"token":token,"publisher":"a"*32,
                                          "places":[["1",0,0,0]],"seq":0}]
            status = session.step(settings,RIG,.1)[2]
            settings["_session_arm"] = status["arm"]
            receiver.poll.return_value = []
            session.accepted(session.step(settings,RIG,.2)[1])
            session.step(settings,RIG,2)
            result = session.step(settings,RIG,2.5)[1]
            if mode=="release":
                self.assertFalse(result)
            else:
                self.assertEqual(result["rgb","red"],65535 if mode=="hold" else 32768)
            if mode=="fade":
                self.assertFalse(session.step(settings,RIG,3.1)[1])


class CellGeometry(unittest.TestCase):
    def test_world_points_and_density(self):
        mapping = config()
        strip = {"targets":[{"id":"strip","length":.5,"per_metre":8}],
                 "centres":[[2,0,1],[2,1,1],[1,0,1],[1,1,1]]}
        mapping["strips"] = [strip]
        plan = make_plan(mapping,RIG)
        self.assertEqual([v.cell for v in plan.pixels],[1,2,3,4])
        self.assertEqual([v.xyz for v in plan.pixels],[(1,0,.5),(1,1,.5),(0,0,.5),(0,1,.5)])
        strip["centres"].pop()
        with self.assertRaises(ValueError):
            make_plan(mapping,RIG)
        del strip["centres"]
        strip["targets"][0]["per_metre"]=0
        with self.assertRaises(ValueError):
            make_plan(mapping,RIG)


class PixelMapTests(unittest.TestCase):
    def test_sparse_delta_preserves_order_and_unchanged_frame_is_empty(self):
        previous = {("z", "red"): 10, ("a", "red"): 20, ("b", "blue"): 30}
        wanted = {("z", "red"): 12, ("a", "red"): 20, ("c", "blue"): 0}
        self.assertEqual(packet(wanted, previous),
                         {"Set": {"values": [["c", "blue", 0], ["z", "red", 12]],
                                  "gone": [["b", "blue"]]}})
        self.assertEqual(packet(previous.copy(), previous), {"Set": {"values": [], "gone": []}})

    def test_batch_chunk_preflight_splits_escaped_rows_exactly(self):
        # Force byte-driven splitting with escaped Unicode, quotes and slashes.
        values = [[f'ø"\\{i}', 'red', 65535] for i in range(32)]
        gone = [[f'old-{i}', 'blue'] for i in range(32)]
        message = {"Set": {"values": values, "gone": gone}}
        with patch.object(p, "MAX_PACKET", 200):
            records = p.batch_records(message, 2**64-1)
            self.assertTrue(all(len(json.dumps(r, separators=(",", ":")).encode())+1 < p.MAX_PACKET
                                for r in records))
            chunks = [r["SetBatch"]["Chunk"] for r in records[1:-1]]
            self.assertEqual([c["sequence"] for c in chunks], list(range(len(chunks))))
            self.assertEqual([r for c in chunks for r in c["values"]], values)
            self.assertEqual([r for c in chunks for r in c["gone"]], gone)
            with self.assertRaises(ValueError):
                p.batch_records({"Set": {"values": [["ø"*100,"red",1]],"gone":[]}}, 1)
        with patch.object(p, "MAX_BATCH_BYTES", 250):
            with self.assertRaises(ValueError):
                p.batch_records(message, 1)

    def test_serpentine_and_exact_16_bit_values(self):
        plan = make_plan(config(), RIG)
        self.assertEqual([p.xyz[:2] for p in plan.pixels],
                         [(0, 0), (.5, 0), (1, 0), (1, 1), (.5, 1), (0, 1)])
        values, preview = render(plan, 0)
        self.assertEqual(len(values), 24)
        self.assertEqual(len(preview), 6)
        self.assertEqual(values["strip", "red_led.2"], 32768)
        self.assertEqual(values["strip", "blue_led.4"], 65535)
        self.assertEqual(values["strip", "red_led.6"], 65535)
        self.assertEqual(render(plan, 0), render(plan, 0))

    def test_explicit_mvr_or_path_points_and_mask_travel(self):
        mapping = config()
        points = [[0, 0, 0], [.2, .5, .2], [.4, .5, .4],
                  [.6, .5, .6], [.8, .5, .8], [1, 0, 1]]
        mapping["strips"][0] = {"targets": [{"id": "strip", "first": 1, "count": 6}],
                                 "points": points}
        mapping["layers"] = [{"kind": "solid", "a": [1, 0, 0, 0],
                              "mask": {"min": [0, 0, 0], "max": [.1, 1, 1],
                                       "travel": [.8, 0, 0], "period": 2}}]
        plan = make_plan(mapping, RIG)
        self.assertEqual([p.xyz for p in plan.pixels], list(map(tuple, points)))
        zero, _ = render(plan, 0)
        one, _ = render(plan, 1)
        self.assertEqual(zero["strip", "red_led.1"], 65535)
        self.assertEqual(one["strip", "red_led.1"], 0)
        self.assertEqual(one["strip", "red_led.5"], 65535)
        self.assertEqual(render(plan, 2), render(plan, 0))
        for bad in [{"points": points[:-1]}, {"points": points, "rotate": 90},
                    {"points": [[0, -1, 0]] * 6}]:
            strip = mapping["strips"][0] | bad
            with self.assertRaises(ValueError):
                make_plan({**mapping, "strips": [strip]}, RIG)

    def test_rotation_reverse_mirror_depth(self):
        mapping = config()
        s = mapping["strips"][0]
        s.update(reverse=True, mirror_x=True, rotate=90, origin=[0, 0, 0], end=[1, 1, 1])
        plan = make_plan(mapping, RIG)
        self.assertEqual(plan.pixels[0].cell, 6)
        self.assertEqual(plan.pixels[-1].cell, 1)
        self.assertEqual(plan.pixels[0].xyz, (1, 1, 0))
        self.assertEqual(plan.pixels[-1].xyz, (0, 1, 1))

    def test_masks_blends_gamma_and_nominal_limit(self):
        mapping = config()
        mapping["types"] = {"LED": {"gamma": 2, "max_sum": 0.5}}
        mapping["layers"] = [
            {"kind": "solid", "a": [.5, 0, 0, 0]},
            {"kind": "solid", "a": [0, 1, 0, 0], "opacity": .5, "blend": "add",
             "mask": {"min": [.4, 0, 0], "max": [.6, 1, 1]}},
        ]
        values, _ = render(make_plan(mapping, RIG), 0)
        self.assertEqual(values["strip", "red_led.1"], 16384)
        self.assertEqual(values["strip", "green_led.1"], 0)
        self.assertEqual(values["strip", "red_led.2"], 16384)
        self.assertEqual(values["strip", "green_led.2"], 16384)
        mapping["types"]["LED"]["max_sum"] = .25
        values, _ = render(make_plan(mapping, RIG), 0)
        self.assertEqual(values["strip", "green_led.2"], 8192)

    def test_rgb_white_conversion_and_no_other_attributes(self):
        mapping = {"strips": [{"targets": [{"id": "rgb"}]}],
                   "layers": [{"kind": "solid", "a": [.1, 0, 0, .4]}]}
        values, _ = render(make_plan(mapping, RIG), 0)
        self.assertEqual(values, {("rgb", "red"): 32768, ("rgb", "green"): 26214,
                                  ("rgb", "blue"): 26214})
        self.assertNotIn(("rgb", "dimmer"), values)

    def test_lumora_inverted_cmy_profiles_and_subtractive_refusal(self):
        mapping = {"strips": [{"targets": [{"id": "bar", "first": 1, "count": 1}]}],
                   "layers": [{"kind": "solid", "a": [1, .5, 0, 0]}]}
        names = ["cyan.1", "magenta.1", "yellow.1"]
        rig = [{"number": 1, "id": "bar", "kind": "generic-bar",
                "attributes": names + ["dimmer.1"], "inverted": names}]
        values, _ = render(make_plan(mapping, rig), 0)
        self.assertEqual(values, {("bar", "cyan.1"): 0, ("bar", "magenta.1"): 32767,
                                  ("bar", "yellow.1"): 65535})
        rig[0]["inverted"] = []
        with self.assertRaises(ValueError):
            make_plan(mapping, rig)

    def test_raster_orientation_alpha_and_validation(self):
        mapping = config()
        # Two rows: top red and transparent green, bottom blue and white.
        raster = {"width": 2, "height": 2, "rgba": base64.b64encode(bytes(
            [255, 0, 0, 255, 0, 255, 0, 0, 0, 0, 255, 255, 255, 255, 255, 255])).decode()}
        mapping["layers"] = [{"kind": "solid", "a": [0, 1, 0, 0]},
                             {"kind": "raster", "raster": raster}]
        values, _ = render(make_plan(mapping, RIG), 0)
        self.assertEqual(values["strip", "blue_led.1"], 65535)
        self.assertEqual(values["strip", "red_led.3"], 65535)
        self.assertEqual(values["strip", "green_led.4"], 65535)
        self.assertEqual(values["strip", "red_led.4"], 0)
        self.assertEqual(values["strip", "red_led.6"], 65535)
        raster["rgba"] = "not valid!"
        with self.assertRaises(ValueError):
            make_plan(mapping, RIG)

    def test_moving_band_explicit_time(self):
        mapping = config()
        mapping["layers"] = [{"kind": "band", "a": [1, 1, 1, 0], "speed": .5, "width": .25}]
        plan = make_plan(mapping, RIG)
        zero, _ = render(plan, 0)
        one, _ = render(plan, 1)
        self.assertEqual(zero["strip", "red_led.1"], 65535)
        self.assertEqual(one["strip", "red_led.1"], 0)
        self.assertEqual(one["strip", "red_led.2"], 65535)
        self.assertEqual(render(plan, 1), render(plan, 1))

    def test_invalid_missing_ambiguous_duplicates_and_nonfinite(self):
        bad = [
            {"targets": [{"id": "missing"}]},
            {"targets": [{"id": "moving"}]},
            {"targets": [{"id": "strip", "first": 1, "count": 7}]},
            {"targets": [{"id": "strip", "first": 1, "count": 513}]},
            {"targets": [{"id": "rgb"}, {"id": "rgb"}]},
            {"targets": [{"id": "rgb"}], "serpentine": "yes"},
            {"targets": [{"id": "rgb"}], "end": [1, math.nan, 0]},
            {"targets": [{"id": "rgb"}], "end": [1, math.inf, 0]},
            {"targets": [{"id": "rgb"}], "rotate": 45},
        ]
        for strip in bad:
            with self.subTest(strip=strip), self.assertRaises(ValueError):
                make_plan({"strips": [strip], "layers": config()["layers"]}, RIG)
        ambiguous = copy.deepcopy(RIG)
        ambiguous[1]["attributes"].append("red_led")
        with self.assertRaises(ValueError):
            make_plan({"strips": [{"targets": [{"id": "rgb"}]}], "layers": config()["layers"]}, ambiguous)
        for setting in ({"opacity": True}, {"kind": "remote"}, {"mask":{"min":[1,1,1],"max":[0,0,0]}}):
            mapping = config()
            mapping["layers"][0].update(setting)
            with self.assertRaises(ValueError):
                make_plan(mapping, RIG)

    def test_arm_token_never_survives_config_rig_or_restart(self):
        counter = iter(f"token-{i}" for i in range(20))
        session = Session(lambda: next(counter))
        settings = {"mapping": config(), "_session_arm": "old-token"}
        msg, wanted, status = session.step(settings, RIG, 0)
        self.assertFalse(status["armed"])
        self.assertEqual(wanted, {})
        settings["_session_arm"] = status["arm"]
        msg, wanted, status = session.step(settings, RIG, 0)
        self.assertTrue(status["armed"])
        self.assertEqual(len(msg["Set"]["values"]), 24)
        session.accepted(wanted)
        # Repeated static frame never steals another plugin's precedence.
        msg, _, _ = session.step(settings, RIG, 0)
        self.assertEqual(msg["Set"], {"values": [], "gone": []})
        settings["mapping"]["layers"][0]["a"] = [0, 1, 0, 0]
        msg, wanted, status = session.step(settings, RIG, 0)
        self.assertFalse(status["armed"])
        self.assertEqual(len(msg["Set"]["gone"]), 24)
        session.accepted(wanted)
        settings["_session_arm"] = status["arm"]
        _, wanted, status = session.step(settings, RIG, 0)
        self.assertTrue(status["armed"])
        session.accepted(wanted)
        changed = copy.deepcopy(RIG)
        changed[0]["number"] = 100
        msg, wanted, status = session.step(settings, changed, 0)
        self.assertFalse(status["armed"])
        self.assertEqual(len(msg["Set"]["gone"]), 24)
        session.accepted(wanted)
        settings["_session_arm"] = status["arm"]
        _, _, status = Session(lambda: "new-process").step(settings, RIG, 0)
        self.assertFalse(status["armed"])

    def test_follow_fixed_world_bounds_and_lease(self):
        session = Session()
        mapping = {"strips": [{"targets": [{"id": "rgb"}],
                               "follow": {"center": [10, 0, 0], "span": 4}}],
                   "layers": config()["layers"]}
        settings = {"mapping": mapping}
        _, _, status = session.step(settings, RIG, 0)
        source = status["geometry"]
        self.assertEqual(source["ids"], ["rgb"])
        self.assertFalse(source["ready"])
        # Early arm cannot start itself when a valid placement arrives.
        settings["_session_arm"] = status["arm"]
        _, _, status = session.step(settings, RIG, .01)
        self.assertNotEqual(status["arm"], settings["_session_arm"])
        frame = {"token": source["token"], "publisher": "a" * 32,
                 "seq": 0, "places": [["rgb", 8, 0, 0]]}
        settings["_session_geometry"] = frame
        _, _, status = session.step(settings, RIG, .05)
        self.assertTrue(status["geometry"]["ready"])
        self.assertFalse(status["armed"])
        settings["_session_arm"] = status["arm"]
        _, wanted, status = session.step(settings, RIG, .1)
        self.assertTrue(status["armed"])
        self.assertEqual(wanted["rgb", "red"], 65535)
        self.assertEqual(status["preview"][0][:3], [0, .5, .5])
        session.accepted(wanted)
        # A competing publisher cannot take over a lease.
        settings["_session_geometry"] = {**frame, "seq": 1, "publisher": "b" * 32,
                                         "places": [["rgb", 12, 0, 0]]}
        msg, wanted, status = session.step(settings, RIG, .2)
        self.assertEqual(msg["Set"], {"values": [], "gone": []})
        settings["_session_geometry"] = {**frame, "seq": 1, "places": [["rgb", 12, 0, 0]]}
        _, wanted, status = session.step(settings, RIG, .3)
        self.assertEqual(wanted["rgb", "blue"], 65535)
        self.assertEqual(status["preview"][0][:3], [1, .5, .5])
        session.accepted(wanted)
        # Leaving the authored world cube is black, not re-normalized.
        settings["_session_geometry"] = {**frame, "seq": 2, "places": [["rgb", 13, 0, 0]]}
        _, wanted, status = session.step(settings, RIG, .4)
        self.assertEqual(set(wanted.values()), {0})
        session.accepted(wanted)
        # Repeated/stale placement expires even while the UI is absent.
        msg, wanted, status = session.step(settings, RIG, 1.7)
        self.assertFalse(status["armed"])
        self.assertFalse(status["geometry"]["ready"])
        self.assertEqual(len(msg["Set"]["gone"]), 3)
        self.assertEqual(wanted, {})
        settings["_session_geometry"] = {**frame, "seq": 3}
        _, wanted, status = session.step(settings, RIG, 1.8)
        self.assertFalse(status["armed"])
        self.assertEqual(wanted, {})

    def test_follow_and_video_both_required_and_bad_placement_releases(self):
        session = Session()
        settings = {"mapping": {"strips": [{"targets": [{"id": "rgb"}],
                     "follow": {"center": [0, 0, 0], "span": 1}}],
                     "layers": [{"kind": "stream"}]}}
        _, _, status = session.step(settings, RIG, 0)
        frame = {"token": status["geometry"]["token"], "publisher": "a" * 32,
                 "seq": 0, "places": [["rgb", 0, 0, 0]]}
        settings["_session_geometry"] = frame
        _, _, status = session.step(settings, RIG, .1)
        self.assertTrue(status["geometry"]["ready"])
        self.assertFalse(status["source"]["ready"])
        settings["_session_arm"] = status["arm"]
        _, _, status = session.step(settings, RIG, .2)
        self.assertFalse(status["armed"])
        settings["_session_frame"] = {"token": status["source"]["token"], "publisher": "b" * 32,
            "seq": 0, "raster": {"width": 1, "height": 1,
                                 "rgba": base64.b64encode(bytes((255, 0, 0, 255))).decode()}}
        _, _, status = session.step(settings, RIG, .3)
        settings["_session_arm"] = status["arm"]
        _, wanted, status = session.step(settings, RIG, .4)
        self.assertTrue(status["armed"])
        session.accepted(wanted)
        settings["_session_geometry"] = {**frame, "seq": 1, "places": []}
        msg, wanted, status = session.step(settings, RIG, .5)
        self.assertFalse(status["armed"])
        self.assertEqual(len(msg["Set"]["gone"]), 3)
        self.assertTrue(status["source"]["ready"])
        self.assertFalse(status["geometry"]["ready"])

    def test_apply_configuration_ack_releases_and_rotates_arm(self):
        session = Session()
        settings = {"mapping": config(), "_session_config": "a" * 32}
        _, _, status = session.step(settings, RIG, 0)
        self.assertEqual(status["configuration"], "a" * 32)
        settings["_session_arm"] = status["arm"]
        _, wanted, status = session.step(settings, RIG, .1)
        self.assertTrue(status["armed"])
        session.accepted(wanted)
        # Reapplying even the exact same durable config invalidates the old arm.
        settings["_session_config"] = "b" * 32
        msg, wanted, status = session.step(settings, RIG, .2)
        self.assertEqual(status["configuration"], "b" * 32)
        self.assertFalse(status["armed"])
        self.assertEqual(wanted, {})
        self.assertTrue(msg["Set"]["gone"])

    def test_external_tracking_combines_desk_and_external_leases(self):
        class Receiver:
            def __init__(self):
                self.address = None
                self.frames = []
            def configure(self, port, token):
                self.address = (port, token)
            def poll(self):
                frames, self.frames = self.frames, []
                return frames
            def close(self):
                self.address = None
                self.frames = []

        receiver = Receiver()
        session = Session(receiver=receiver)
        rig = RIG + [{"number": 44, "id": "second", "attributes": ["red","green","blue"]}]
        mapping = {"strips": [{"targets": [{"id": "rgb"}, {"id": "second"}],
            "follow": {"center": [0,0,0], "span": 2}}],
            "layers": config()["layers"], "tracking": {"second": "performer-201"}}
        settings = {"mapping": mapping}
        _, _, status = session.step(settings, rig, 0)
        self.assertEqual(status["geometry"]["ids"], ["rgb"])
        self.assertEqual(status["tracking"]["ids"], ["performer-201"])
        self.assertIsNone(receiver.address)
        source = status["tracking"]
        settings["_session_tracking"] = {"token": source["token"], "port": 9462}
        _, _, status = session.step(settings, rig, .1)
        self.assertEqual(receiver.address, (9462, source["token"]))
        frame = {"token": source["token"], "publisher": "a"*32, "seq": 0,
                 "places": [["performer-201", 1, 0, 0]]}
        receiver.frames = [frame]
        _, _, status = session.step(settings, rig, .2)
        self.assertTrue(status["tracking"]["ready"])
        self.assertFalse(status["geometry"]["ready"])
        settings["_session_arm"] = status["arm"]
        _, _, status = session.step(settings, rig, .3)
        self.assertFalse(status["armed"])
        settings["_session_geometry"] = {"token": status["geometry"]["token"], "publisher": "b"*32,
                                         "seq": 0, "places": [["rgb",-1,0,0]]}
        _, _, status = session.step(settings, rig, .4)
        settings["_session_arm"] = status["arm"]
        _, wanted, status = session.step(settings, rig, .5)
        self.assertTrue(status["armed"])
        self.assertEqual(wanted["rgb","red"], 65535)
        self.assertEqual(wanted["second","blue"], 65535)
        session.accepted(wanted)
        # Bad sender and replay cannot move or refresh the tracking source.
        receiver.frames = [{**frame, "publisher": "c"*32, "seq": 1,
                            "places": [["performer-201",-1,0,0]]},frame]
        _, wanted, status = session.step(settings, rig, .6)
        self.assertEqual(wanted["second","blue"], 65535)
        receiver.frames = [{**frame,"seq":1,"places":[["performer-201",-1,0,0]]}]
        _, wanted, status = session.step(settings, rig, .7)
        self.assertEqual(wanted["second","red"], 65535)
        session.accepted(wanted)
        # Desk stays fresh but independent external source expires.
        settings["_session_geometry"]["seq"] = 1
        msg, wanted, status = session.step(settings, rig, 2.0)
        self.assertFalse(status["armed"])
        self.assertFalse(status["tracking"]["ready"])
        self.assertIsNone(status["tracking"]["port"])
        self.assertIsNone(receiver.address)
        self.assertEqual(len(msg["Set"]["gone"]), 6)
        self.assertEqual(wanted, {})
        self.assertNotEqual(status["tracking"]["token"], source["token"])
        _, _, status = session.step(settings, rig, 2.1)
        self.assertIsNone(receiver.address)
        for bad in ({"unknown":"one"}, {"second":"bad marker"}, {"rgb":"same","second":"same"}):
            with self.assertRaises(ValueError):
                make_plan({**mapping,"tracking":bad},rig)

    def test_spectra_multichannel_calibrated_cell_and_validation(self):
        rig = [{"id": "six", "number": 1, "kind": "six-colour",
                "attributes": ["red.1", "green.1", "blue.1", "white.1", "amber.1", "lime.1", "dimmer.1", "pan", "uv.1"]}]
        matrix = {"red": [.5, 0, 0], "green": [0, .4, 0], "blue": [0, 0, .9],
                  "white": [.1, .2, .3], "amber": [.4, .2, 0], "lime": [0, .4, .1]}
        calibration = {"revision": 1, "matrix": matrix, "reached": [True, False, True]}
        mapping = {"strips": [{"targets": [{"id": "six", "first": 1, "count": 1}]}],
                   "layers": [{"kind": "solid", "a": [1, .5, 0, 0]}],
                   "types": {"six-colour": {"spectra": calibration}}}
        values, _ = render(make_plan(mapping, rig), 0)
        self.assertEqual(values["six", "red.1"], 32768)
        self.assertEqual(values["six", "amber.1"], 32768)
        self.assertEqual(values["six", "lime.1"], 13107)
        self.assertEqual(len(values), 6)
        for bad in ({"pan": [0, 0, 0]}, {"uv": [0, 0, 0]}, {"red": [1, 1, 0]}):
            broken = copy.deepcopy(mapping)
            broken["types"]["six-colour"]["spectra"]["matrix"].update(bad)
            with self.assertRaises(ValueError):
                make_plan(broken, rig)
        broken = copy.deepcopy(mapping)
        del broken["types"]["six-colour"]["spectra"]["matrix"]["amber"]
        with self.assertRaises(ValueError):
            make_plan(broken, rig)
        # Calibrated source samples are linearized from encoded sRGB bytes.
        mapping["layers"] = [{"kind": "raster", "raster": {"width": 1, "height": 1,
            "rgba": base64.b64encode(bytes((128, 0, 0, 255))).decode()}}]
        values, _ = render(make_plan(mapping, rig), 0)
        self.assertEqual(values["six", "red.1"], 7073)

    def test_video_lease_requires_fresh_source_and_explicit_rearm(self):
        session = Session()
        mapping = {"strips": [{"targets": [{"id": "rgb"}]}],
                   "layers": [{"kind": "stream"}]}
        settings = {"mapping": mapping}
        _, _, status = session.step(settings, RIG, 0)
        source = status["source"]["token"]
        old_arm = status["arm"]
        self.assertTrue(status["source"]["required"])
        self.assertFalse(status["source"]["ready"])
        # Premature arm is invalidated; never starts when a frame arrives.
        settings["_session_arm"] = old_arm
        _, _, status = session.step(settings, RIG, .01)
        self.assertNotEqual(status["arm"], old_arm)
        frame = {"token": source, "publisher": "a" * 32, "seq": 0,
                 "raster": {"width": 1, "height": 1,
                            "rgba": base64.b64encode(bytes((255, 0, 0, 255))).decode()}}
        settings["_session_frame"] = frame
        _, wanted, status = session.step(settings, RIG, .1)
        self.assertTrue(status["source"]["ready"])
        self.assertFalse(status["armed"])
        self.assertEqual(wanted, {})
        settings["_session_arm"] = status["arm"]
        _, wanted, status = session.step(settings, RIG, .2)
        session.accepted(wanted)
        self.assertTrue(status["armed"])
        self.assertEqual(wanted["rgb", "red"], 65535)
        self.assertEqual(wanted["rgb", "green"], 0)
        # Another publisher cannot replace the current one.
        settings["_session_frame"] = {**frame, "publisher": "b" * 32, "seq": 2}
        _, wanted, status = session.step(settings, RIG, .3)
        self.assertEqual(status["source"]["publisher"], "a" * 32)
        self.assertEqual(wanted["rgb", "red"], 65535)
        settings["_session_frame"] = {**frame, "seq": 1,
            "raster": {"width": 1, "height": 1,
                "rgba": base64.b64encode(bytes((0, 255, 0, 255))).decode()}}
        _, wanted, status = session.step(settings, RIG, .5)
        session.accepted(wanted)
        self.assertEqual(wanted["rgb", "green"], 65535)
        # The cached frame is not a heartbeat.
        msg, wanted, status = session.step(settings, RIG, 1.8)
        session.accepted(wanted)
        self.assertFalse(wanted)
        self.assertEqual(len(msg["Set"]["gone"]), 3)
        self.assertFalse(status["armed"])
        self.assertFalse(status["source"]["ready"])
        self.assertNotEqual(status["source"]["token"], source)
        # Old source and even increasing frame sequence cannot revive output.
        settings["_session_frame"]["seq"] = 2
        _, wanted, status = session.step(settings, RIG, 1.9)
        self.assertFalse(wanted)
        settings["_session_frame"] = {**frame, "token": status["source"]["token"]}
        _, wanted, status = session.step(settings, RIG, 2)
        self.assertFalse(wanted)
        self.assertTrue(status["source"]["ready"])
        settings["_session_arm"] = status["arm"]
        _, wanted, status = session.step(settings, RIG, 2.1)
        session.accepted(wanted)
        self.assertTrue(status["armed"])
        # A malformed new frame from the owner releases the entire layer mix.
        settings["_session_frame"] = {**settings["_session_frame"], "seq": 1,
                                      "raster": {"width": 17, "height": 1, "rgba": ""}}
        msg, wanted, status = session.step(settings, RIG, 2.2)
        self.assertFalse(status["armed"])
        self.assertFalse(wanted)
        self.assertEqual(len(msg["Set"]["gone"]), 3)

    def test_release_invalidates_old_session_arm(self):
        session = Session()
        settings = {"mapping": config()}
        _, _, status = session.step(settings, RIG, 0)
        old = status["arm"]
        settings["_session_arm"] = old
        _, values, status = session.step(settings, RIG, 0)
        self.assertTrue(status["armed"])
        session.accepted(values)
        settings.pop("_session_arm")
        msg, wanted, status = session.step(settings, RIG, 0)
        self.assertNotEqual(old, status["arm"])
        self.assertEqual(len(msg["Set"]["gone"]), 24)
        session.accepted(wanted)
        settings["_session_arm"] = old
        _, wanted, status = session.step(settings, RIG, 0)
        self.assertFalse(status["armed"])
        self.assertFalse(wanted)

    def test_invalid_during_active_releases_only_mapped_keys(self):
        session = Session()
        settings = {"mapping": config()}
        _, _, status = session.step(settings, RIG, 0)
        settings["_session_arm"] = status["arm"]
        _, wanted, _ = session.step(settings, RIG, 0)
        session.accepted(wanted)
        msg, new, status = session.step(settings, RIG[1:], 0)
        self.assertFalse(status["armed"])
        self.assertTrue(status["error"])
        self.assertEqual(set(map(tuple, msg["Set"]["gone"])), set(wanted))
        self.assertFalse(msg["Set"]["values"])
        self.assertFalse(new)
        self.assertEqual(packet({("a", "red"): 2}, {("a", "red"): 1, ("b", "blue"): 1}),
                         {"Set": {"values": [["a", "red", 2]], "gone": [["b", "blue"]]}})


class NamedSources(unittest.TestCase):
    def test_loss_policies_and_no_automatic_restart(self):
        for loss in ("all", "layer"):
            session = Session()
            mapping = {"strips":[{"targets":[{"id":"rgb"}]}],
                       "stream_input":"multiple", "loss":loss,
                       "layers":[{"kind":"stream","source":"a"},
                                 {"kind":"stream","source":"b","blend":"add"}]}
            settings = {"mapping":mapping}
            _,_,status = session.step(settings,RIG,0)
            settings["_session_movies"] = {"token":status["source"]["token"],
                                           "files":{"a":{"id":"a"},"b":{"id":"b"}}}
            with patch.object(p.video,"FileVideo") as factory:
                from unittest.mock import Mock
                a,b = Mock(),Mock()
                factory.side_effect = [a,b]
                a.poll.return_value = (1,1,bytes([255,0,0,255]))
                b.poll.return_value = (1,1,bytes([0,255,0,255]))
                _,_,status = session.step(settings,RIG,.1)
                settings["_session_arm"] = status["arm"]
                _,values,_ = session.step(settings,RIG,.2)
                self.assertEqual(values["rgb","green"],65535)
                session.accepted(values)
                b.poll.side_effect = ValueError()
                _,values,status = session.step(settings,RIG,.3)
                if loss == "all":
                    self.assertFalse(values)
                    self.assertFalse(status["armed"])
                else:
                    self.assertEqual(values["rgb","red"],65535)
                    self.assertEqual(values["rgb","green"],0)
                session.step(settings,RIG,.4)
                self.assertEqual(factory.call_count,2)
                session.close()

    def test_transform_and_bounds(self):
        source = p.atlas([(2,1,bytes([255,0,0,255,0,255,0,255])),None])
        spec = {"kind":"stream","source":"one",
                "picture":{"turn":180,"zoom":[.5,1],"move":[.1,0],"crop":[.5,0,.5,1]}}
        layer, = p.parse_layers([spec])
        self.assertEqual(p.sample(layer,(.5,.5,0),0,source)[0],(0,1,0,0))
        self.assertEqual(p.sample(layer,(0,.5,0),0,source)[1],0)
        with self.assertRaises(ValueError):
            p.parse_layers([dict(spec,source=str(i)) for i in range(5)])

    def test_last_movie_lost_keeps_background_and_decoder_reason(self):
        session = Session()
        self.addCleanup(session.close)
        settings = {"mapping":{"strips":[{"targets":[{"id":"rgb"}]}],
                    "stream_input":"multiple","loss":"layer",
                    "layers":[{"kind":"solid","a":[1,0,0,0]},
                              {"kind":"stream","source":"front"}]}}
        _,_,status = session.step(settings,RIG,0)
        settings["_session_movie_0"] = {"token":status["source"]["token"],
                                        "name":"front","command":{"id":"1"}}
        settings["_session_arm"] = status["arm"]
        with patch.object(p.video,"FileVideo") as factory:
            movie = factory.return_value
            movie.poll.return_value = (1,1,bytes([0,255,0,255]))
            _,values,_ = session.step(settings,RIG,.1)
            self.assertEqual(values["rgb","green"],65535)
            session.accepted(values)
            movie.poll.side_effect = ValueError("Install ffmpeg or configure its path")
            for t in (.2,.3):
                _,values,status = session.step(settings,RIG,t)
                self.assertTrue(status["armed"])
                self.assertEqual(values["rgb","red"],65535)
                self.assertEqual(values["rgb","green"],0)
                self.assertIn("front: Install ffmpeg",status["source"]["error"])
            factory.assert_called_once()

    def test_stream_only_releases_last_source_and_rejects_empty_arm(self):
        session = Session()
        self.addCleanup(session.close)
        settings = {"mapping":{"strips":[{"targets":[{"id":"rgb"}]}],
                    "stream_input":"multiple","loss":"layer",
                    "layers":[{"kind":"stream","source":"front"}]}}
        _,_,status = session.step(settings,RIG,0)
        settings["_session_arm"] = status["arm"]
        _,values,status = session.step(settings,RIG,.1)
        self.assertFalse(status["armed"])
        self.assertFalse(values)
        settings["_session_movie_0"] = {"token":status["source"]["token"],
                                        "name":"front","command":{"id":"1"}}
        with patch.object(p.video,"FileVideo") as factory:
            movie = factory.return_value
            movie.poll.return_value = (1,1,bytes([0,255,0,255]))
            _,_,status = session.step(settings,RIG,.2)
            self.assertFalse(status["armed"])
            settings["_session_arm"] = status["arm"]
            _,held,status = session.step(settings,RIG,.3)
            self.assertTrue(status["armed"])
            self.assertTrue(held)
            session.accepted(held)
            movie.poll.side_effect = ValueError("Video ended")
            change,values,status = session.step(settings,RIG,.4)
            self.assertFalse(values)
            self.assertFalse(status["armed"])
            self.assertNotEqual(status["arm"],settings["_session_arm"])
            self.assertEqual(set(map(tuple,change["Set"]["gone"])),set(held))

    def test_stop_one_slot_preserves_another(self):
        session = Session()
        self.addCleanup(session.close)
        settings = {"mapping":{"strips":[{"targets":[{"id":"rgb"}]}],
                    "stream_input":"multiple","loss":"layer",
                    "layers":[{"kind":"stream","source":name} for name in ("front","back")]}}
        _,_,status = session.step(settings,RIG,0)
        for i,name in enumerate(("front","back")):
            settings[f"_session_movie_{i}"] = {"token":status["source"]["token"],
                                               "name":name,"command":{"id":name}}
        with patch.object(p.video,"FileVideo") as factory:
            from unittest.mock import Mock
            front,back = Mock(),Mock()
            factory.side_effect = [front,back]
            front.poll.return_value = back.poll.return_value = (1,1,bytes([255,0,0,255]))
            session.step(settings,RIG,.1)
            settings["_session_movie_1"]["command"] = None
            session.step(settings,RIG,.2)
            back.close.assert_called_once()
            front.close.assert_not_called()
            self.assertEqual(front.poll.call_count,2)


if __name__ == "__main__":
    unittest.main()
