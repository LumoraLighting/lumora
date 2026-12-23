"""Shared vectors for lumora/selection.py (see tools/gen_vectors.py)."""
from lumora.selection import NamedGroups, Selection

ERRORS = (ValueError, KeyError, TypeError, AttributeError)


def attempt(fn):
    try:
        return {"ok": fn()}
    except ERRORS:
        return {"error": True}


def selection_cases():
    ids_list = [
        [], ["a"], ["a", "b"], ["a", "b", "c"], ["a", "b", "c", "d"],
        ["a", "b", "c", "d", "e"], list("abcdefg"), list("abcdefgh"),
        ["café", "\U0001f600", "q\"\\\n"], [str(i) for i in range(10)],
    ]
    cases = []
    for ids in ids_list:
        cases.append({"ids": ids, "call": "reverse", "args": [],
                      **attempt(lambda ids=ids: Selection(ids).reverse().ids())})
        for n in [1, 2, 3, 4, 7, 100, 2 ** 62, 0, -1, True, 1.5, "2", None]:
            for off in [0, 1, 2, 5, 100, 2 ** 62, -1, True, 0.0, None]:
                if (n, off) not in [(1, 0), (2, 0), (3, 1), (7, 2), (100, 5), (0, 0), (2, -1),
                                    (3, 100), (2 ** 62, 2 ** 62), (2, 2 ** 62), (4, 1),
                                    (1.5, 0), (True, 0), ("2", 0), (None, 0), (1, True),
                                    (2, 0.0), (2, None), (-1, 0), (1, 5), (2, 2)]:
                    continue
                cases.append({"ids": ids, "call": "every_nth", "args": [n, off],
                              **attempt(lambda ids=ids, n=n, off=off:
                                        Selection(ids).every_nth(n, off).ids())})
        for size in [1, 2, 3, 4, 100, 2 ** 62, 0, -1, True, 1.5, "2", None]:
            cases.append({"ids": ids, "call": "blocks", "args": [size],
                          **attempt(lambda ids=ids, size=size: Selection(ids).blocks(size))})
        for count in [1, 2, 3, 4, 5, 11, 0, -1, True, 1.5, "2", None]:
            cases.append({"ids": ids, "call": "groups", "args": [count],
                          **attempt(lambda ids=ids, count=count: Selection(ids).groups(count))})
        cases.append({"ids": ids, "call": "wings", "args": [],
                      **attempt(lambda ids=ids: [list(p) for p in Selection(ids).wings()])})
    return cases


def construct_cases():
    inputs = [
        [], ["a"], ["a", "b", "a"], ["a", ""], [""], ["a", 1], [None], [True], [["a"]],
        "abc", b"abc", "", None, 5, ["é", "\U0001f600"], ["a", "A"], ["a", "a "],
    ]
    return [{"ids": ids if not isinstance(ids, bytes) else {"bytes": ids.decode()},
             **attempt(lambda ids=ids: Selection(ids).ids())} for ids in inputs]


def op_scenarios():
    scenarios = [
        [],
        [["add", "a"], ["add", "b"], ["add", "c"]],
        [["add", "a"], ["add", "a"], ["add", ""], ["add", 1], ["add", None]],
        [["remove", "a"]],
        [["add", "a"], ["add", "b"], ["add", "c"], ["remove", "b"], ["add", "b"],
         ["remove", "zz"], ["remove", "a"], ["remove", "a"], ["remove", 1]],
        [["add", "é"], ["add", "\U0001f600"], ["remove", "é"]],
    ]
    out = []
    for ops in scenarios:
        sel, failed = Selection(), []
        for i, op in enumerate(ops):
            try:
                getattr(sel, op[0])(op[1])
            except ERRORS:
                failed.append(i)
        out.append({"ops": ops, "failed": failed, "ids": sel.ids(), "len": len(sel)})
    return out


def group_scenarios():
    scenarios = [
        [],
        [["set", "b", ["x", "y"]], ["set", "a", ["z"]]],
        [["set", "a", ["z", "y", "x"]], ["set", "a", ["q"]], ["get", "a"]],
        [["set", "a", ["x", "x"]], ["set", "", ["x"]], ["set", "a", [""]], ["set", "a", [1]],
         ["set", "a", "xyz"], ["set", "a", None], ["set", 1, ["x"]], ["set", "a", [["x"]]]],
        [["set", "a", ["x"]], ["set", "b", ["x"]], ["get", "a"], ["get", "zz"], ["get", ""],
         ["remove", "a"], ["get", "a"], ["remove", "a"], ["remove", "zz"]],
        [["set", "café", ["\U0001f600", "q\"\\\n\t\u0001\u007f"]],
         ["set", "\U0001f600", []], ["set", "Z", ["a"]], ["set", "a", ["b"]]],
        [["set", "e", []]],
    ]
    out = []
    for ops in scenarios:
        groups, failed, got = NamedGroups(), [], []
        for i, op in enumerate(ops):
            try:
                result = getattr(groups, op[0])(*op[1:])
                if op[0] == "get":
                    got.append([i, result])
            except ERRORS:
                failed.append(i)
        out.append({"ops": ops, "failed": failed, "gets": got, "names": groups.names(),
                    "dumps": groups.dumps()})
    return out


def loads_cases():
    texts = [
        "{}", " { } ", "[]", "null", "1", '"x"', "", "{",
        '{"a":["x","y"]}', '{"b":["y"],"a":["x"]}', '{ "a" : [ "x" , "y" ] }',
        '{"a":[]}', '{"":["x"]}', '{"a":["x","x"]}', '{"a":["x",""]}', '{"a":[""]}',
        '{"a":"x"}', '{"a":null}', '{"a":{}}', '{"a":[1]}', '{"a":[null]}',
        '{"a":[["x"]]}', '{"a":["x"],"a":["y"]}', '{"a":["x"],"b":["x"]}',
        '{"a":["x"],"b":[]}', '{"a":["x"],"b":5}',
        '{"caf\\u00e9":["\\ud83d\\ude00","q\\"\\\\\\n\\u007f"]}',
        '{"café":["😀"]}',
        '{"a":[{"k":1,"k":2}]}', '{"a":["x"]} x', '{"a":["x"]}  ',
    ]
    return [{"input": t, **attempt(lambda t=t: NamedGroups.loads(t).dumps())} for t in texts]


def vectors():
    return {"selection": selection_cases(), "construct": construct_cases(),
            "ops": op_scenarios(), "group_ops": group_scenarios(),
            "group_loads": loads_cases()}
