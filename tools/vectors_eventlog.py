"""Shared vectors for lumora.eventlog (picked up by tools/gen_vectors.py)."""
import os
import tempfile

from lumora.eventlog import EventLog

ERRORS = (ValueError, KeyError, TypeError, AttributeError)
NAN = "nan"  # JSON cannot hold NaN; the string marks an invalid timestamp


def ts_arg(ts):
    return float("nan") if ts == NAN else ts


def reducer(state, ev):
    return state + [[ev["type"], ev["payload"]]]


def run_op(log, op):
    if op[0] == "append":
        return log.append(op[1], op[2], ts_arg(op[3]))
    if op[0] == "undo":
        return log.undo(ts_arg(op[1]))
    return log.redo(ts_arg(op[1]))


def snapshot(log, path):
    with open(path, "rb") as f:
        text = f.read().decode("ascii")
    return {"file": text, "len": len(log), "active": log.active_events(),
            "state": log.state(reducer, []), "can_undo": log.can_undo(),
            "can_redo": log.can_redo()}


def vectors():
    ops_cases = []
    op_lists = [
        [],
        [["append", "add", {"b": 1, "a": [2]}, 10], ["undo", 11]],
        [["append", "a", 1, 1], ["append", "b", 2, 2], ["undo", 3], ["undo", 4],
         ["redo", 5], ["append", "c", 3, 6], ["redo", 7], ["undo", 8], ["undo", 9],
         ["undo", 10]],
        [["undo", 1]],
        [["redo", 1]],
        [["append", "a", None, 1], ["undo", 2], ["redo", 3], ["redo", 4]],
        [["append", "undo", None, 1]],
        [["append", "redo", None, 1]],
        [["append", "", None, 1]],
        [["append", "a", 1, NAN], ["append", "a", 2, 1]],
        [["append", "a", 1, True]],
        [["append", "a", 1, "5"]],
        [["append", "a", 1, None]],
        [["append", "a", 1, 0], ["append", "a", 1.0, 1.0], ["append", "a", 1, -0.0],
         ["append", "a", 1, 1e16], ["append", "a", 1, 1e15], ["append", "a", 1, 1e-5],
         ["append", "a", 1, 1e-4], ["append", "a", 1, 123456789.125],
         ["append", "a", 1, 1.5e300], ["append", "a", 1, 5e-324],
         ["append", "a", 1, 0.1], ["append", "a", 1, -2.5e-7], ["append", "a", 1, 1e22],
         ["append", "a", 1, 12345678901234567.0], ["append", "a", 1, 2 ** 53 + 1],
         ["append", "a", 1, 2 ** 63], ["append", "a", 1, -2 ** 63]],
        [["append", "t", {"f": 1.0, "e": 1e16, "s": 1e-7, "i": 2 ** 63 - 1, "n": -2 ** 63,
                          "u": 2 ** 64 - 1, "z": -0.0, "x": 0.30000000000000004}, 1]],
        [["append", "t", {"z": 1, "a": {"y": [], "b": {}}, "m": [[], [[]], {}]}, 1]],
        [["append", "ué\U0001f600", "café \U0001f600 \u0001\u007f\"\\\n\t ", 1],
         ["append", "k", {"é": 1, "\U0001f600": 2, "z": 3, "￿": 4,
                          "\U00010000": 5, "퟿": 6}, 2]],
        [["append", "a", [True, False, None, "x", 1, 2.5], 1]],
        [["append", "a", 1, 1], ["append", "b", 2, 2], ["undo", 3], ["append", "c", 3, 4],
         ["redo", 5], ["undo", 6], ["undo", 7], ["undo", 8], ["redo", 9]],
    ]
    for ops in op_lists:
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "log.jsonl")
            log = EventLog(path)
            results = []
            for op in ops:
                try:
                    results.append(run_op(log, op))
                except ERRORS:
                    results.append(None)
            if not os.path.exists(path):
                open(path, "wb").close()
            ops_cases.append({"ops": ops, "results": results, **snapshot(log, path)})

    ok = lambda seq, p, t="add", ts=0: (  # noqa: E731
        '{"payload":%s,"seq":%d,"ts":%s,"type":"%s","v":1}\n' % (p, seq, ts, t))
    line1, line2 = ok(1, '"a"'), ok(2, '"b"')
    loads = [
        "",
        line1,
        line1 + line2,
        line1 + ok(2, "null", "undo"),
        line1 + ok(2, "null", "undo") + ok(3, "null", "redo"),
        line1 + ok(2, "null", "undo") + ok(3, '"c"'),
        line1 + '{"payload":"b","se',
        line1 + line2.rstrip("\n"),
        line1 + "{oops",
        '{"payload":"a","seq":1,"ts":0,"type":"add","v":1}',
        "\n",
        line1 + "\n",
        "garbage\n" + line2,
        line1 + "{oops\nx",
        line1 + ok(3, '"c"'),
        line1 + line1,
        line2,
        '{"payload":"a","seq":1,"ts":0,"type":"add","v":2}\n',
        '{"payload":"a","seq":1,"ts":0,"type":"add","v":1.0}\n',
        '{"payload":"a","seq":1,"ts":0,"type":"add","v":true}\n',
        '{"payload":"a","seq":1,"ts":0,"type":"add","v":"1"}\n',
        '{"seq":1,"ts":0,"type":"add","v":1}\n',
        '{"x":1,"payload":"a","seq":1,"ts":0,"type":"add","v":1}\n',
        '{"payload":"a","seq":true,"ts":0,"type":"add","v":1}\n',
        '{"payload":"a","seq":1.0,"ts":0,"type":"add","v":1}\n',
        '{"payload":"a","seq":"1","ts":0,"type":"add","v":1}\n',
        '{"payload":"a","seq":1,"ts":true,"type":"add","v":1}\n',
        '{"payload":"a","seq":1,"ts":"0","type":"add","v":1}\n',
        '{"payload":"a","seq":1,"ts":null,"type":"add","v":1}\n',
        '{"payload":"a","seq":1,"ts":0,"type":"","v":1}\n',
        '{"payload":"a","seq":1,"ts":0,"type":5,"v":1}\n',
        '{"payload":null,"seq":1,"ts":0,"type":"undo","v":1}\n',
        line1 + ok(2, "null", "redo"),
        "[1]\n",
        "null\n",
        '{"payload":"a","seq":1,"ts":1.5e+16,"type":"add","v":1}\n',
        '{ "v" : 1 , "seq" : 1 , "type" : "add" , "payload" : {"b":1,"a":2} , "ts" : 3 }\n',
        '{"payload":"caf\\u00e9 \\ud83d\\ude00","seq":1,"ts":0,"type":"add","v":1}\n',
        '{"payload":"a","seq":1,"ts":0,"type":"add","v":1}\r\n',
    ]
    then = ["append", "next", {"k": [1, 2]}, 99]
    load_cases = []
    for text in loads:
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "log.jsonl")
            with open(path, "wb") as f:
                f.write(text.encode("utf-8"))
            case = {"input": text}
            try:
                log = EventLog(path)
            except ERRORS:
                case["error"] = True
                load_cases.append(case)
                continue
            case["ok"] = {**snapshot_loaded(log, text), "then": {}}
            tail = log.ignored_tail
            case["ok"]["ignored_tail"] = tail
            try:
                case["ok"]["then"] = {"seq": run_op(log, then), **snapshot(log, path)}
            except ERRORS:
                case["ok"]["then"] = {"error": True}
            load_cases.append(case)
    return {"ops": ops_cases, "loads": load_cases, "then": then}


def snapshot_loaded(log, text):
    return {"len": len(log), "active": log.active_events(),
            "state": log.state(reducer, []), "can_undo": log.can_undo(),
            "can_redo": log.can_redo()}
