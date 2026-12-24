"""Shared vectors for lumora/cues.py (see tools/gen_vectors.py)."""
from lumora.cues import CueList

ERRORS = (ValueError, KeyError, TypeError, AttributeError)


def summary(cl):
    return {
        "dumps": cl.dumps(),
        "order": cl.order(),
        "states": {cid: [[f, a, v, s] for (f, a), (v, s) in sorted(cl.state_at(cid).items())]
                   for cid in cl.order()},
    }


def run_op(cl, op):
    name = op[0]
    if name == "add":
        cl.add_cue(op[1], op[2], {(f, a): v for f, a, v in op[3]})
    elif name == "set":
        cl.set_value(op[1], op[2], op[3], op[4], cue_only=op[5])
    elif name == "release":
        cl.release(op[1], op[2], op[3])
    elif name == "block":
        cl.make_block(op[1])
    elif name == "renumber":
        cl.renumber(op[1], op[2])
    elif name == "link":
        cl.link(op[1], op[2], op[3], op[4])
    elif name == "update":
        cl.update_links(op[1], {(f, a): v for f, a, v in op[2]})
    elif name == "delete":
        cl.delete_cue(op[1])
    elif name == "follow":
        cl.set_follow(op[1], op[2])
    elif name == "hang":
        cl.set_hang(op[1], op[2])
    elif name == "part_time":
        cl.set_part_time(op[1], op[2], op[3])
    elif name == "put":
        cl.put_in_part(op[1], op[2], [(f, a) for f, a in op[3]])
    elif name == "take":
        cl.take_from_parts(op[1], [(f, a) for f, a in op[2]])
    elif name == "remove_part":
        cl.remove_part(op[1], op[2])
    else:
        raise AssertionError(name)


def scenario(ops):
    """Run every op; failed ops are recorded by index and the run continues."""
    cl = CueList()
    failed = []
    for i, op in enumerate(ops):
        try:
            run_op(cl, op)
        except ERRORS:
            failed.append(i)
    return {"failed": failed, **summary(cl)}


def loads_case(text):
    try:
        return {"input": text, "ok": summary(CueList.loads(text))}
    except ERRORS:
        return {"input": text, "error": True}


def vectors():
    base = [["add", "a", "1", [["f1", "dim", 100], ["f2", "dim", 200]]],
            ["add", "b", "2", [["f1", "dim", 300]]],
            ["add", "c", "3", [["f2", "dim", None]]]]
    # f1 dim comes from preset p in cues a and b, f2 dim from q in cue a
    linked = base + [["link", "a", "f1", "dim", "p"], ["link", "b", "f1", "dim", "p"],
                     ["link", "a", "f2", "dim", "q"]]
    time = {"up_us": 1, "down_us": 2, "delay_us": 3, "curve": "ease-in"}
    # cue a has two parts, f1 dim in part 2 and f2 dim in part 10
    parted = base + [["part_time", "a", 2, time], ["part_time", "a", 10, time],
                     ["put", "a", 2, [["f1", "dim"], ["f2", "dim"]]],
                     ["put", "a", 10, [["f2", "dim"]]]]
    scenarios = [
        parted,
        parted + [["put", "a", 10, [["f1", "dim"]]], ["part_time", "a", 2, {"up_us": 9, "down_us": 9}]],
        parted + [["take", "a", [["f1", "dim"], ["f9", "dim"]]], ["remove_part", "a", 10],
                  ["remove_part", "a", 50]],
        parted + [["remove_part", "a", 2], ["remove_part", "a", 10]],
        # bad ones change nothing
        parted + [["part_time", "a", 0, time], ["part_time", "a", 100, time],
                  ["part_time", "a", True, time], ["part_time", "a", 1.0, time],
                  ["part_time", "a", 1, None], ["part_time", "a", 1, {"up_us": -1, "down_us": 1}],
                  ["part_time", "zz", 1, time], ["put", "a", 3, [["f1", "dim"]]],
                  ["put", "a", 10, [["f1", "dim"], ["f9", "dim"]]], ["put", "zz", 2, []],
                  ["take", "zz", []], ["remove_part", "a", 0], ["remove_part", "zz", 1]],
        # a release is a change; blocking and releasing in a block take it out
        parted + [["release", "a", "f1", "dim"]],
        parted + [["release", "a", "f1", "dim"], ["block", "a"]],
        parted + [["block", "a"], ["release", "a", "f1", "dim"]],
        # delete: the parts of the deleted cue go with it
        parted + [["delete", "a"]],
        parted + [["part_time", "b", 1, time], ["put", "b", 1, [["f1", "dim"]]], ["delete", "a"]],
        # a block taken over drops releases, also from parts
        parted + [["release", "b", "f1", "dim"], ["part_time", "b", 1, time],
                  ["put", "b", 1, [["f1", "dim"]]], ["block", "a"], ["delete", "a"]],
        linked,
        # bad links change nothing
        linked + [["link", "zz", "f1", "dim", "p"], ["link", "a", "f9", "dim", "p"],
                  ["link", "c", "f2", "dim", "p"], ["link", "a", "f1", "dim", ""],
                  ["link", "a", "f1", "dim", None], ["link", "a", "", "dim", "p"]],
        # update rewrites linked values only; a missing key loses its link
        linked + [["update", "p", [["f1", "dim", 7], ["f2", "dim", 8]]]],
        linked + [["update", "p", []], ["update", "p", [["f1", "dim", 7]]]],
        linked + [["update", "zz", [["f1", "dim", 7]]]],
        linked + [["update", "p", [["f1", "dim", 65536]]]],
        # a new value or a release removes the link, a relink replaces it
        linked + [["set", "a", "f1", "dim", 5, False], ["release", "b", "f1", "dim"],
                  ["link", "a", "f2", "dim", "r"], ["update", "q", [["f2", "dim", 9]]]],
        # cue-only and block copies keep the link
        linked + [["set", "b", "f2", "dim", 5, True], ["set", "b", "f1", "dim", 6, True],
                  ["update", "p", [["f1", "dim", 7]]]],
        linked + [["set", "a", "f2", "dim", 5, True], ["update", "q", [["f2", "dim", 9]]]],
        linked + [["block", "b"], ["update", "q", [["f2", "dim", 9]]],
                  ["release", "b", "f2", "dim"]],
        # delete: the next cue takes over what it lacks
        linked + [["delete", "a"], ["update", "q", [["f2", "dim", 9]]]],
        linked + [["delete", "b"], ["update", "p", [["f1", "dim", 7]]]],
        linked + [["delete", "c"], ["delete", "zz"], ["delete", "c"]],
        linked + [["block", "b"], ["delete", "a"]],
        linked + [["block", "b"], ["delete", "b"]],
        linked + [["block", "b"], ["block", "c"], ["delete", "b"]],
        linked + [["delete", "a"], ["delete", "b"], ["delete", "c"], ["add", "a", "1", []]],
        # hang: set, also negative, and cleared
        base + [["hang", "a", 5], ["hang", "b", -5], ["hang", "c", 0]],
        base + [["hang", "a", -86400000000], ["hang", "b", 86400000000]],
        base + [["hang", "a", -5], ["hang", "a", None]],
        # a follow takes the hang away and the other way round, clearing one
        # leaves the other
        base + [["follow", "a", 5], ["hang", "a", -5], ["hang", "b", 5], ["follow", "b", 5]],
        base + [["follow", "a", 5], ["hang", "a", None], ["hang", "b", -5],
                ["follow", "b", None]],
        # bad hangs change nothing, also not the follow
        base + [["follow", "a", 5], ["hang", "a", -86400000001], ["hang", "a", 86400000001],
                ["hang", "a", 1.0], ["hang", "a", True], ["hang", "a", "1"],
                ["hang", "zz", 1], ["hang", "zz", None]],
        [],
        base,
        # numeric ordering, not text ordering
        [["add", "x", "10", []], ["add", "y", "9", []], ["add", "z", "9.5", []],
         ["add", "w", "2.25", []], ["add", "v", "2.5", []]],
        # equal numbers are duplicates however written
        [["add", "a", "1", []], ["add", "b", "1.0", []], ["add", "c", "01", []],
         ["add", "d", "1.50", []], ["add", "e", "1.5", []]],
        [["add", "a", "0", []], ["add", "b", "0.0", []], ["add", "c", "00.00", []]],
        [["add", "a", "1", []], ["add", "a", "2", []]],
        # invalid numbers
        [["add", "a", "", []], ["add", "b", "-1", []], ["add", "c", "1.", []],
         ["add", "d", ".5", []], ["add", "e", "1e2", []], ["add", "f", " 1", []],
         ["add", "g", "1 ", []], ["add", "h", "1\n", []], ["add", "i", "1.2.3", []],
         ["add", "j", "١", []], ["add", "k", 1, []], ["add", "l", None, []],
         ["add", "m", "+1", []], ["add", "n", "99999999999999999999999.000000001", []]],
        # invalid ids, values, keys
        [["add", "", "1", []], ["add", 1, "2", []], ["add", None, "3", []]],
        [["add", "a", "1", [["f", "d", 65536]]], ["add", "b", "2", [["f", "d", -1]]],
         ["add", "c", "3", [["f", "d", True]]], ["add", "d", "4", [["f", "d", 1.5]]],
         ["add", "e", "5", [["f", "d", "1"]]], ["add", "f", "6", [["", "d", 1]]],
         ["add", "g", "7", [["f", "", 1]]], ["add", "h", "8", [["f", 1, 1]]],
         ["add", "i", "9", [["f", "d", 0], ["f", "e", 65535]]]],
        # tracking and release
        base + [["add", "d", "4", [["f1", "dim", None], ["f3", "dim", 5]]]],
        # insert between cues: tracking follows number, not insertion order
        base + [["add", "m", "1.5", [["f2", "dim", 999]]]],
        # renumber
        base + [["renumber", "c", "0.5"], ["renumber", "a", "2"], ["renumber", "a", "2.0"],
                ["renumber", "a", "1.0"], ["renumber", "zz", "9"], ["renumber", "a", "x"]],
        # set_value: plain edits track forward
        base + [["set", "a", "f1", "dim", 7, False], ["set", "b", "f9", "pan", 8, False]],
        # cue only: next cue gets the previous value, a release, or is untouched
        base + [["set", "a", "f1", "dim", 7, True]],
        base + [["set", "a", "f3", "dim", 7, True]],
        base + [["set", "b", "f1", "dim", 7, True]],
        base + [["set", "c", "f1", "dim", 7, True]],
        base + [["set", "b", "f2", "dim", 1, True]],
        base + [["set", "a", "f1", "dim", 7, True], ["set", "a", "f1", "dim", 8, True]],
        # cue only skips a following block
        base + [["block", "b"], ["set", "a", "f1", "dim", 7, True],
                ["set", "a", "f2", "dim", 9, False]],
        # bad edits change nothing
        base + [["set", "zz", "f1", "dim", 1, False], ["set", "a", "", "dim", 1, False],
                ["set", "a", "f1", "", 1, False], ["set", "a", "f1", "dim", 65536, True],
                ["set", "a", "f1", "dim", -1, True], ["set", "a", "f1", "dim", None, False],
                ["set", "a", "f1", "dim", True, False], ["set", "a", "f1", "dim", 1.0, False],
                ["release", "zz", "f1", "dim"], ["release", "a", "", "dim"],
                ["block", "zz"]],
        # release in plain and block cues
        base + [["release", "a", "f1", "dim"], ["release", "b", "f2", "dim"],
                ["release", "c", "f2", "dim"]],
        base + [["block", "b"], ["release", "b", "f1", "dim"], ["release", "b", "f9", "x"]],
        # block cues
        base + [["block", "b"]],
        base + [["block", "a"], ["block", "c"]],
        base + [["block", "b"], ["set", "a", "f1", "dim", 1, False],
                ["set", "a", "f2", "dim", 2, False]],
        base + [["block", "b"], ["set", "b", "f5", "dim", 5, False], ["block", "b"]],
        base + [["block", "c"], ["add", "d", "4", [["f2", "dim", 1]]]],
        [["add", "a", "1", []], ["block", "a"]],
        # unicode ids and escapes
        [["add", "café", "1", [["\U0001f600", "q\"\\\n\t\u0001\u007f", 5]]],
         ["add", "\U0001f600", "2", [["é", "é", None]]]],
        # sorted change output regardless of insertion order
        [["add", "a", "1", [["z", "b", 1], ["a", "z", 2], ["a", "b", 3], ["m", "m", 4]]]],
        [["add", "a", "1", [["m", "m", 4], ["a", "b", 3], ["a", "z", 2], ["z", "b", 1]]]],
    ]
    loads = [
        "[]",
        " [ ] ",
        "{}",
        '""',
        "null",
        "1",
        "true",
        "",
        "[",
        '"x"',
        '{"a": 1}',
        '[{"id":"a","number":"1","block":false,"changes":[]}]',
        '[{"changes":[{"value":5,"attribute":"d","fixture":"f"}],"block":true,'
        '"number":"2.50","id":"b"},{"id":"a","number":"1","block":false,'
        '"changes":[{"fixture":"f","attribute":"d","value":null}]}]',
        '[{"id":"a","number":"1","block":false,"changes":{}}]',
        '[{"id":"a","number":"1","block":false,"changes":""}]',
        '[{"id":"a","number":"1","block":false,"changes":{"x":1}}]',
        '[{"id":"a","number":"1","block":false,"changes":"x"}]',
        '[{"id":"a","number":"1","block":false,"changes":null}]',
        '[{"id":"a","number":"1","block":false}]',
        '[{"id":"a","number":"1","changes":[]}]',
        '[{"id":"a","number":"1","block":0,"changes":[]}]',
        '[{"id":"a","number":"1","block":"false","changes":[]}]',
        '[{"id":"a","number":"1","block":null,"changes":[]}]',
        '[{"id":"a","number":"1","block":false,"changes":[],"extra":[1,{"k":null}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d",'
        '"value":1,"extra":true}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d"}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","value":1}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"attribute":"d","value":1}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d",'
        '"value":1},{"fixture":"f","attribute":"d","value":2}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d",'
        '"value":1},{"fixture":"f","attribute":"e","value":2}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d",'
        '"value":65536}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d",'
        '"value":-1}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d",'
        '"value":65535}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d",'
        '"value":1.0}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d",'
        '"value":1e2}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d",'
        '"value":true}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d",'
        '"value":"1"}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d",'
        '"value":18446744073709551616}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":1,"attribute":"d",'
        '"value":1}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"","attribute":"d",'
        '"value":1}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":null,'
        '"value":1}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[1]}]',
        '[{"id":"a","number":"1","block":false,"changes":["x"]}]',
        '[{"id":"a","number":"1","block":false,"changes":[[]]}]',
        '[{"id":"","number":"1","block":false,"changes":[]}]',
        '[{"id":1,"number":"1","block":false,"changes":[]}]',
        '[{"number":"1","block":false,"changes":[]}]',
        '[{"id":"a","block":false,"changes":[]}]',
        '[{"id":"a","number":1,"block":false,"changes":[]}]',
        '[{"id":"a","number":"x","block":false,"changes":[]}]',
        '[{"id":"a","number":"1","block":false,"changes":[]},'
        '{"id":"a","number":"2","block":false,"changes":[]}]',
        '[{"id":"a","number":"1","block":false,"changes":[]},'
        '{"id":"b","number":"1.0","block":false,"changes":[]}]',
        '[{"id":"a","number":"1","block":false,"changes":[]},1]',
        '[{"id":"a","number":"1","block":false,"changes":[]},[]]',
        '[{"id":"a","number":"1","block":false,"changes":[]},null]',
        '[{"id":"a","number":"1","block":false,"id":"b","changes":[]}]',
        '[{"id":"caf\\u00e9\\ud83d\\ude00","number":"1","block":true,"changes":[{"fixture":'
        '"\\u00e9","attribute":"q\\"\\\\\\n\\u007f","value":0}]}]',
        '[{"id":"é😀","number":"1","block":true,"changes":[{"fixture":"é","attribute":"😀",'
        '"value":9}]}]',
        # a block that still holds a release, and a block following plain cues
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d",'
        '"value":5}]},{"id":"b","number":"2","block":true,"changes":[{"fixture":"f",'
        '"attribute":"d","value":null},{"fixture":"g","attribute":"d","value":6}]}]',
    ]
    loads += [
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d","value":1,"preset":"p"}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d","value":1,"preset":null}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d","value":1,"preset":""}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d","value":1,"preset":1}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d","value":null,"preset":"p"}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d","value":null,"preset":null}]}]',
        '[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d","value":1,"preset":"é\\n"}]}]',
    ]
    timing = [
        '"timing":{"up_us":1,"down_us":2}',
        '"timing":{"up_us":0,"down_us":86400000000,"delay_us":3,"curve":"ease-in-out","x":1},"follow_us":0',
        '"timing":null,"follow_us":null',
        '"follow_us":86400000000',
        '"follow_us":86400000001',
        '"follow_us":-1',
        '"follow_us":1.0',
        '"follow_us":true',
        '"name":"Vers \\u00e6 \\"1\\"","follow_us":5',
        '"name":null',
        '"name":""',
        '"name":1',
        '"name":[]',
        '"follow_us":"1"',
        '"hang_us":0', '"hang_us":5,"name":"x","mib":true', '"hang_us":-5', '"hang_us":null',
        '"hang_us":86400000000', '"hang_us":-86400000000',
        '"hang_us":86400000001', '"hang_us":-86400000001',
        '"hang_us":1.0', '"hang_us":true', '"hang_us":"1"',
        '"follow_us":5,"hang_us":5', '"follow_us":0,"hang_us":0',
        '"follow_us":5,"hang_us":null', '"follow_us":null,"hang_us":-5',
        '"tempo":2000', '"tempo":30000,"name":"x"', '"tempo":null', '"tempo":1999',
        '"tempo":30001', '"tempo":12000.0', '"tempo":"12000"', '"tempo":true',
        '"times":{"pan":{"up_us":1,"down_us":2},"colour":{"up_us":3,"down_us":4,"delay_us":5,"curve":"ease-in"}}',
        '"times":{"\\u00e6 \\"":{"up_us":1,"down_us":2}},"timing":{"up_us":1,"down_us":2},"tempo":2000',
        '"times":{}', '"times":null', '"times":{"pan":null}', '"times":[]', '"times":1',
        '"times":{"":{"up_us":1,"down_us":2}}', '"times":{"":null}', '"times":{"pan":{"up_us":1}}',
        '"times":{"pan":{"up_us":-1,"down_us":2}}', '"times":{"pan":5}',
        '"shifts":{"pan":{"from":"middle","units":["\\u00e6","q"],"us":5,"x":1},'
        '"all":{"us":0,"units":[],"from":"ends"}},"mib":true,"name":"x"',
        '"shifts":{"all":{"from":"start","units":["p"],"us":86400000001}}',
        '"shifts":{"all":{"from":"up","units":["p"],"us":1}}',
        '"shifts":{"all":{"from":"start","units":["p","p"],"us":1}}',
        '"shifts":{"all":{"from":"start","units":[""],"us":1}}',
        '"shifts":{"all":{"from":"start","units":{},"us":1}}',
        '"shifts":{"all":{"from":"start","units":["p"]}}',
        '"shifts":{"all":{"units":["p"],"us":1}}',
        '"shifts":{"":{"from":"start","units":["p"],"us":1}}',
        '"shifts":{"all":null}', '"shifts":null', '"shifts":{}', '"shifts":[]',
        '"mib":false', '"mib":null', '"mib":1',
        '"assert":true,"mib":true', '"assert":false', '"assert":null', '"assert":1',
        '"timing":{}',
        '"timing":{"up_us":1}',
        '"timing":{"down_us":1}',
        '"timing":[]',
        '"timing":1',
        '"timing":{"up_us":-1,"down_us":2}',
        '"timing":{"up_us":1,"down_us":null}',
        '"timing":{"up_us":1,"down_us":86400000001}',
        '"timing":{"up_us":1,"down_us":2,"delay_us":null}',
        '"timing":{"up_us":1,"down_us":2,"delay_us":1.5}',
        '"timing":{"up_us":1,"down_us":2,"curve":"Linear"}',
        '"timing":{"up_us":1,"down_us":2,"curve":null}',
        '"timing":{"up_us":1,"down_us":2,"curve":1}',
        '"timing":{"up_us":1,"down_us":2,"curve":[]}',
    ]
    one = '"time":{"up_us":1,"down_us":2}'
    key = '{"fixture":"f","attribute":"d"}'
    parts = [
        '{"2":{"keys":[' + key + '],' + one + '},"10":{"keys":[],' + one + '}}',
        "{}", "null", "[]", "1",
        '{"0":{"keys":[],' + one + '}}', '{"100":{"keys":[],' + one + '}}',
        '{"01":{"keys":[],' + one + '}}', '{"+1":{"keys":[],' + one + '}}',
        '{"x":{"keys":[],' + one + '}}', '{"1":null}', '{"1":{"keys":[]}}',
        '{"1":{"keys":[],"time":null}}', '{"1":{' + one + '}}', '{"1":{"keys":{},' + one + '}}',
        '{"1":{"keys":[{"fixture":"f"}],' + one + '}}',
        '{"1":{"keys":[{"fixture":"g","attribute":"d"}],' + one + '}}',
        '{"1":{"keys":[' + key + ',' + key + '],' + one + '}}',
        '{"1":{"keys":[' + key + '],' + one + '},"2":{"keys":[' + key + '],' + one + '}}',
    ]
    loads += ['[{"id":"a","number":"1","block":false,"changes":[{"fixture":"f","attribute":"d",'
              '"value":1}],"parts":' + p + "}]" for p in parts]
    loads += ['[{"id":"a","number":"1","block":false,"changes":[],' + t + "}]"
              for t in timing]
    return {"scenarios": [{"ops": ops, **scenario(ops)} for ops in scenarios],
            "loads": [loads_case(t) for t in loads]}
