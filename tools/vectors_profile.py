"""Shared vectors for lumora/profile.py (discovered by gen_vectors.py)."""
import json

from lumora.patch import Patch
from lumora.profile import Profile, render_frames

ERRORS = (ValueError, KeyError, TypeError, AttributeError)


def attempt(fn):
    try:
        return {"ok": fn()}
    except ERRORS:
        return {"error": True}


ROWS = [("dim", 1, 5, 0), ("pan", 2, 4, 0x8000), ("shutter", 3, None, 0x1200)]


def prof(channels=6, rows=ROWS):
    return Profile("Acme", "Synth", "Mode A", channels, rows)


def good():
    return prof().dumps()


def mixing(**lists):
    rows = [("cyan", 1, 4, 0), ("magenta", 2, None, 0), ("yellow", 3, None, 0),
            ("white", 5, None, 0)]
    return Profile("A", "RGBW", "m", 5, rows, **lists).dumps()


def bar(dimmed, *dimmers):
    rows = [("cyan.1", 1, None, 0), ("cyan.2", 2, 3, 0), ("white.2", 4, None, 0)]
    rows += [(n, 5 + i, None, 65535) for i, n in enumerate(dimmers)]
    data = {"manufacturer": "A", "model": "Bar", "mode": "m", "channels": 6,
            "attributes": [dict(zip(("name", "coarse", "fine", "default"), r))
                           for r in rows],
            "inverted": ["cyan.1", "cyan.2"], "dimmed": dimmed}
    return json.dumps(data)


def parts(value, channels=6):
    data = json.loads(prof(channels).dumps())
    return json.dumps({**data, "parts": value})


ALL = ["cyan.1", "cyan.2", "white.2"]


def loads_inputs():
    g = good()
    m = mixing(inverted=["yellow", "cyan"], dimmed=["cyan"])
    return [
        *(parts(p) for p in ([5, 1], [1, 2, 3], [6], [], [3, 4], [6, 0], [7, -1],
                             [5, "1"], [5.0, 1], [5, True], None, 6, "51")),
        parts([512, 512], 512), parts([513, 1], 512),
        parts([512, 512], 512).replace('"channels": 512', '"channels": 1024')
        .replace('"coarse": 3', '"coarse": 1024'),
        *(json.dumps(dict(json.loads(bar(ALL)), cell_um=places)) for places in (
            {"2": [100, -500, 0], "1": [0, 0, 0]}, {"3": [0, 0, 0]},
            {"1": [0, 0, 1000000001]}, {"1": [True, 1, 2]}, None)),
        bar(ALL), bar(ALL, "dimmer"), bar(ALL, "dimmer.2"),
        bar(["cyan.1", "dimmer.2"], "dimmer.2"),
        bar(["dimmer.2"], "dimmer", "dimmer.2"), bar(["dimmer.1"]),
        g,
        '{"manufacturer":"a","model":"b","mode":"c","channels":1,"attributes":[]}',
        ' {"mode":"c","model":"b","manufacturer":"a","channels":2,'
        '"attributes":[{"name":"z","coarse":2,"default":65535},'
        '{"default":1,"coarse":1,"name":"caf\\u00e9\\ud83d\\ude00","fine":null}]} ',
        '{"manufacturer":"é😀","model":"\\n\\"","mode":"m","channels":1,"extra":1,'
        '"attributes":[{"name":"a","coarse":1,"fine":null,"default":0,"x":0}]}',
        g.replace('"name":"pan"', '"name":"dim"'),
        g.replace('"coarse":3', '"coarse":1'),
        g.replace('"coarse":3', '"coarse":7'),
        g.replace('"coarse":3', '"coarse":0'),
        g.replace('"fine":5', '"fine":7'),
        g.replace('"fine":5', '"fine":1'),
        g.replace('"fine":5', '"fine":"5"'),
        g.replace('"default":4608', '"default":65536'),
        g.replace('"default":4608', '"default":-1'),
        g.replace('"default":4608', '"default":1.0'),
        g.replace('"default":4608', '"default":true'),
        g.replace('"default":4608', '"default":null'),
        g.replace('"channels":6', '"channels":0'),
        g.replace('"channels":6', '"channels":513'),
        g.replace('"channels":6', '"channels":6.0'),
        g.replace('"channels":6', '"channels":"6"'),
        g.replace('"manufacturer":"Acme"', '"manufacturer":""'),
        g.replace('"manufacturer":"Acme"', '"manufacturer":1'),
        g.replace('"model":"Synth"', '"model":null'),
        g.replace('"mode":"Mode A"', '"mode":""'),
        g.replace('"name":"dim"', '"name":""'),
        g.replace('"name":"dim"', '"name":5'),
        g.replace('"coarse":3,', ""),
        g.replace('"default":4608,', ""),
        g.replace('"manufacturer":"Acme",', ""),
        g.replace('"channels":6,', ""),
        '{"manufacturer":"a","model":"b","mode":"c","channels":1}',
        '{"manufacturer":"a","model":"b","mode":"c","channels":1,"attributes":[1]}',
        *(g.replace('"name":"shutter"', '"name":"shutter","transition":' + t)
          for t in ('"fade"', '"snap"', '"locked"', '"Snap"', '""', "null", "1",
                    "[]")),
        *(g.replace('"name":"shutter"', '"name":"shutter","physical":' + t)
          for t in ('{"from":-270,"to":270,"unit":"deg"}',
                    '{"unit":"K","to":3000.0,"from":6700,"x":1}',
                    '{"from":52,"to":3.5,"unit":"deg"}',
                    '{"from":0.0004,"to":-0.0126,"unit":"deg"}',
                    '{"from":100000,"to":-1e5,"unit":"K"}',
                    '{"from":100001,"to":0,"unit":"K"}',
                    '{"from":1,"to":1.0001,"unit":"K"}',
                    '{"from":0,"to":1,"unit":"k"}', '{"from":0,"to":1}',
                    '{"from":0,"unit":"deg"}', '{"from":true,"to":2,"unit":"K"}',
                    '{"from":"0","to":2,"unit":"K"}', "null", "1", "[]")),
        m,
        m.replace('["cyan"]', "[]"),
        m.replace('["cyan"]', '["nope"]'),
        m.replace('["cyan"]', '["cyan","cyan"]'),
        m.replace('["cyan"]', '["dimmer"]'),
        m.replace('["cyan"]', '"cyan"'),
        m.replace('["cyan"]', "[1]"),
        m.replace('["cyan"]', "null"),
        m.replace('"white"', '"dimmer"'),
        "[]",
        "null",
        "",
        "{",
    ]


def new_cases():
    rows = [
        [("a", 1, None, 0)],
        [("a", 1, 2, 65535), ("b", 6, None, 1)],
        [("a", 1, None, 0), ("a", 2, None, 0)],
        [("a", 1, None, 0), ("b", 1, None, 0)],
        [("a", 1, 2, 0), ("b", 2, None, 0)],
        [("a", 1, 1, 0)],
        [("a", 7, None, 0)],
        [("a", 0, None, 0)],
        [("a", -1, None, 0)],
        [("a", 1, 7, 0)],
        [("a", 1, None, 65536)],
        [("a", 1, None, -1)],
        [("a", True, None, 0)],
        [("a", 1, 2.0, 0)],
        [("a", 1, None, 1.5)],
        [("", 1, None, 0)],
        [("a", 1, None, 0, "fade"), ("b", 2, None, 0, "snap"),
         ("c", 3, None, 0, "locked"), ("d", 4, None, 0)],
        [("a", 1, None, 0, "jump")],
    ]
    return [{"channels": 6, "rows": r,
             **attempt(lambda r=r: prof(rows=r).dumps())} for r in rows] + [
        {"channels": c, "rows": [["a", 1, None, 0]],
         **attempt(lambda c=c: prof(channels=c, rows=[("a", 1, None, 0)]).dumps())}
        for c in (0, 1, 512, 513, -1, True, 2.5)]


def render_cases():
    def patch(*adds):
        p = Patch()
        for a in adds:
            p.add(*a)
        return p

    two = [("f1", 1, 10, 6), ("f2", 2, 1, 6)]
    mini = Profile("A", "B", "C", 2, [("v", 1, 2, 0x0102)]).dumps()
    wide = Profile("A", "B", "C", 512, [("v", 1, 512, 0xABCD)]).dumps()
    mixed = Profile("A", "B", "C", 2, [("s", 1, None, 0x1200, "snap"),
                                       ("l", 2, None, 0x3400, "locked")]).dumps()
    five = Profile("A", "B", "C", 5, [("x", 1, None, 0)]).dumps()
    ink = ["cyan", "magenta", "yellow"]
    rgbw = mixing(inverted=ink, dimmed=ink + ["white"])
    plain = mixing(inverted=ink)
    five_two = [("f1", 1, 1, 5), ("f2", 1, 6, 5)]
    bars = [("f1", 1, 1, 6), ("f2", 1, 7, 6), ("f3", 1, 13, 6)]
    kinds = {"f1": bar(ALL), "f2": bar(ALL, "dimmer"),
             "f3": bar(["cyan.1", "dimmer.2"], "dimmer.2")}
    cases = [
        # Several start addresses. "dim" has its coarse byte in one part and its
        # fine byte in another.
        ([("f1", 1, 10, 4), ("f1", 3, 512, 1, 3), ("f1", 1, 9, 1, 2)],
         {"f1": parts([4, 1, 1])}, [["f1", "dim", 0x1234], ["f1", "pan", 0x5678]]),
        ([("f1", 1, 10, 4), ("f1", 3, 512, 1, 3)], {"f1": parts([4, 1, 1])}, []),
        ([("f1", 1, 10, 5)], {"f1": parts([5, 1])}, []),
        ([("f1", 1, 10, 1), ("f1", 1, 20, 5, 2)], {"f1": parts([5, 1])}, []),
        ([("f1", 1, 10, 6), ("f1", 1, 20, 1, 2)], {"f1": good()}, []),
        ([("f1", 1, 10, 5, 2)], {"f1": good()}, []),
        # Cells: a dimmer for each, below the one for all.
        (bars, kinds, []),
        (bars, kinds, [[f, a, v] for f in kinds for a, v in
                       (("dimmer", 0xC000), ("dimmer.1", 0x8000),
                        ("cyan.2", 0x1234), ("white.2", 0xFFFF))]),
        (bars, kinds, [["f1", "dimmer", 65535], ["f1", "dimmer.2", 0],
                       ["f2", "dimmer.2", 0x4000], ["f3", "dimmer.2", 0x4000]]),
        # Colour mixing with and without a dimmer of its own.
        (five_two, {"f1": rgbw, "f2": plain}, []),
        (five_two, {"f1": rgbw, "f2": plain},
         [["f1", "dimmer", 65535], ["f1", "cyan", 0x1234], ["f2", "cyan", 0x1234]]),
        (five_two, {"f1": rgbw, "f2": plain},
         [["f1", "dimmer", 0x8000], ["f1", "yellow", 65535], ["f1", "white", 0x4321],
          ["f2", "yellow", 65535]]),
        (five_two, {"f1": rgbw, "f2": plain}, [["f2", "dimmer", 1]]),
        # (patch adds, {fixture: profile text}, [[fixture, attr, value]])
        ([], {}, []),
        (two, {"f1": good(), "f2": good()}, []),
        (two, {"f1": good(), "f2": good()},
         [["f1", "dim", 0x1234], ["f1", "pan", 65535], ["f2", "shutter", 0xFFFF],
          ["f2", "dim", 0]]),
        (two, {"f1": good(), "f2": good()},
         [["f1", "dim", 65535], ["f1", "pan", 0], ["f1", "shutter", 255]]),
        ([("f1", 1, 1, 2), ("f2", 1, 511, 2), ("a", 3, 3, 2)],
         {"f1": mini, "f2": mini, "a": mini}, [["a", "v", 0xFFFF]]),
        ([("w", 7, 1, 512)], {"w": wide}, [["w", "v", 0x0102]]),
        ([("w", 7, 1, 512)], {"w": wide}, []),
        # first universe in patch is not the lowest
        ([("z", 9, 1, 2), ("y", 2, 5, 2)], {"z": mini, "y": mini},
         [["z", "v", 0x7F80]]),
        ([("m", 1, 1, 2)], {"m": mixed}, [["m", "s", 0xFF00]]),
        # errors
        ([("m", 1, 1, 2)], {"m": mixed}, [["m", "l", 0x3400]]),
        (two, {"f1": good()}, []),
        (two, {"f1": good(), "f2": good(), "f3": good()}, []),
        (two, {"f1": good(), "f2": good()}, [["zz", "dim", 1]]),
        (two, {"f1": good(), "f2": good()}, [["f1", "nope", 1]]),
        (two, {"f1": good(), "f2": good()}, [["f1", "dim", 65536]]),
        (two, {"f1": good(), "f2": good()}, [["f1", "dim", -1]]),
        (two, {"f1": good(), "f2": good()}, [["f1", "dim", True]]),
        (two, {"f1": good(), "f2": good()}, [["f1", "dim", 1.0]]),
        (two, {"f1": good(), "f2": good()}, [["f1", "dim", "1"]]),
        (two, {"f1": good(), "f2": good()}, [["f1", "dim", 1], ["f1", "bad", 1]]),
        ([("f1", 1, 1, 6), ("f2", 1, 7, 5)], {"f1": good(), "f2": five},
         [["f2", "x", 1]]),
        ([("f1", 1, 1, 5)], {"f1": good()}, []),
    ]
    out = []
    for adds, profiles, values in cases:
        def run(adds=adds, profiles=profiles, values=values):
            frames = render_frames(
                patch(*adds),
                {f: Profile.loads(t) for f, t in profiles.items()},
                {(f, a): v for f, a, v in values})
            return {str(u): b.hex() for u, b in sorted(frames.items())}
        out.append({"patch": [list(a) for a in adds], "profiles": profiles,
                    "values": values, **attempt(run)})
    return out


def vectors():
    loads = [{"input": t, **attempt(lambda t=t: Profile.loads(t).dumps())}
             for t in loads_inputs()]
    return {"loads": loads, "new": new_cases(), "render": render_cases()}
