"""Pure Step 15 pixel tests. No engine connection or DMX."""
import base64
import copy
import math
import unittest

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


class PixelMapTests(unittest.TestCase):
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


if __name__ == "__main__":
    unittest.main()
