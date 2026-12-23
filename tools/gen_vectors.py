"""Write shared test vectors from the Python reference modules.

Usage: python3 tools/gen_vectors.py [--check]
Writes vectors/{fixtures,patch,link}.json, and vectors/<name>.json for every
tools/vectors_<name>.py, which must define vectors() returning JSON data. Add
new modules that way instead of editing this file. With --check, writes nothing
and exits 1 if the committed files differ. Offline, standard library only.
"""
import glob
import importlib
import json
import os
import sys

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
sys.path.insert(0, ROOT)
from lumora.fixtures import FixtureRegistry  # noqa: E402
from lumora.link import unregistered_fixtures  # noqa: E402
from lumora.patch import Patch  # noqa: E402

ERRORS = (ValueError, KeyError, TypeError, AttributeError)


def attempt(fn):
    try:
        return {"ok": fn()}
    except ERRORS:
        return {"error": True}


def fixtures_vectors():
    loads = [
        "{}",
        '{"a": 1}',
        '{"b":2,"a":1}',
        '{ "z" : 10 , "a" : 3 }',
        '{"caf\\u00e9": 1, "\\ud83d\\ude00": 2, "q\\"\\\\\\n\\t\\u0001\\u007f": 3}',
        '{"café": 1, "😀": 2}',
        '{"a": 1}  ',
        '{"a": 1, "a": 2}',
        '{"a": 1, "b": 1}',
        '{"a": 0}',
        '{"a": -1}',
        '{"a": 1.0}',
        '{"a": 1e2}',
        '{"a": true}',
        '{"a": "1"}',
        '{"a": null}',
        '{"a": []}',
        "[]",
        "null",
        "",
        '{"a": 1',
    ]
    cases = []
    for text in loads:
        def run(t=text):
            return FixtureRegistry.loads(t).dumps()
        cases.append({"input": text, **attempt(run)})
    ops = [
        [["add", 1, "a"], ["add", 2, "b"]],
        [["add", 1, "a"], ["add", 1, "b"]],
        [["add", 1, "a"], ["add", 2, "a"]],
        [["add", 0, "a"]],
        [["add", 1, "a"], ["add", 2, "b"], ["renumber", {"a": 2, "b": 1}]],
        [["add", 1, "a"], ["add", 2, "b"], ["renumber", {"a": 2}]],
        [["add", 1, "a"], ["add", 2, "b"], ["renumber", {"zz": 5}]],
        [["add", 1, "a"], ["renumber", {"a": 0}]],
        [["add", 1, "a"], ["add", 2, "b"], ["renumber", {"a": 3}], ["add", 1, "c"]],
        [["add", 5, "é"], ["add", 6, "\U0001f600"]],
    ]
    op_cases = []
    for seq in ops:
        def run(seq=seq):
            reg = FixtureRegistry()
            for op in seq:
                if op[0] == "add":
                    reg.add(op[1], op[2])
                else:
                    reg.renumber(op[1])
            return reg.dumps()
        op_cases.append({"ops": seq, **attempt(run)})
    return {"loads": cases, "ops": op_cases}


def patch_vectors():
    loads = [
        "[]",
        *('[{"fixture":"a","universe":2,"address":1,"channels":4%s},'
          '{"fixture":"a","universe":1,"address":9,"channels":2%s}]' % p
          for p in (("", ',"part":2'), (',"part":3', ',"part":1'), ("", ""),
                    (',"part":2', ',"part":2'), ("", ',"part":0'),
                    ("", ',"part":-1'), ("", ',"part":2.0'), ("", ',"part":true'),
                    ("", ',"part":"2"'), ("", ',"part":null'))),
        '[{"fixture":"a","universe":1,"address":1,"channels":4},'
        '{"fixture":"a","universe":1,"address":4,"channels":1,"part":2}]',
        '[{"fixture":"a","universe":1,"address":1,"channels":4}]',
        '[{"universe":2,"fixture":"y","channels":4,"address":1},'
        '{"fixture":"x","universe":1,"address":20,"channels":4},'
        '{"fixture":"w","universe":1,"address":1,"channels":4}]',
        ' [ {"fixture":"caf\\u00e9\\ud83d\\ude00","universe":1,"address":512,"channels":1} ] ',
        '[{"fixture":"é😀\\n\\"","universe":1,"address":1,"channels":1,"extra":null}]',
        '[{"fixture":"a","fixture":"b","universe":1,"address":1,"channels":1}]',
        '[{"fixture":"a","universe":1,"address":1,"channels":2},'
        '{"fixture":"b","universe":1,"address":2,"channels":1}]',
        '[{"fixture":"a","universe":1,"address":1,"channels":1},'
        '{"fixture":"a","universe":2,"address":1,"channels":1}]',
        '[{"fixture":"","universe":1,"address":1,"channels":1}]',
        '[{"fixture":1,"universe":1,"address":1,"channels":1}]',
        '[{"fixture":"a","universe":0,"address":1,"channels":1}]',
        '[{"fixture":"a","universe":1,"address":0,"channels":1}]',
        '[{"fixture":"a","universe":1,"address":513,"channels":1}]',
        '[{"fixture":"a","universe":1,"address":510,"channels":4}]',
        '[{"fixture":"a","universe":1,"address":1,"channels":0}]',
        '[{"fixture":"a","universe":1.0,"address":1,"channels":1}]',
        '[{"fixture":"a","universe":1,"address":true,"channels":1}]',
        '[{"fixture":"a","universe":1,"address":1,"channels":"1"}]',
        '[{"fixture":"a","universe":-1,"address":1,"channels":1}]',
        '[{"fixture":"a","universe":1,"address":1}]',
        "[1]",
        "[null]",
        "null",
        "",
        "[",
    ]
    cases = []
    for text in loads:
        def run(t=text):
            return Patch.loads(t).dumps()
        cases.append({"input": text, **attempt(run)})
    ops = [
        [["a", 1, 1, 512]],
        [["a", 1, 1, 512], ["b", 1, 1, 1]],
        [["a", 1, 10, 5], ["b", 1, 6, 5]],
        [["a", 1, 10, 5], ["b", 1, 14, 5]],
        [["a", 1, 10, 5], ["b", 1, 15, 5], ["c", 2, 10, 5]],
        [["a", 1, 10, 5], ["b", 1, 5, 5]],
        [["a", 1, 10, 5], ["b", 1, 5, 6]],
        [["a", 1, 10, 5], ["a", 3, 1, 1]],
        [["b", 1, 1, 513]],
        [["b", 2, 510, 4]],
        [["b", 0, 1, 1]],
        [["b", 2, 1, 0]],
        [["", 2, 1, 1]],
        [["b", 2, True, 1]],
        [["b", 2, 1.5, 1]],
    ]
    op_cases = []
    for seq in ops:
        def run(seq=seq):
            p = Patch()
            for args in seq:
                p.add(*args)
            return p.dumps()
        op_cases.append({"adds": seq, **attempt(run)})
    return {"loads": cases, "adds": op_cases}


def link_vectors():
    patches = [
        "[]",
        '[{"fixture":"c","universe":1,"address":1,"channels":1},'
        '{"fixture":"c","universe":2,"address":2,"channels":1,"part":2}]',
        '[{"fixture":"a","universe":1,"address":1,"channels":1},'
        '{"fixture":"b","universe":1,"address":2,"channels":1}]',
        '[{"fixture":"z","universe":1,"address":1,"channels":1},'
        '{"fixture":"m","universe":2,"address":1,"channels":1},'
        '{"fixture":"a","universe":3,"address":1,"channels":1}]',
    ]
    registries = ["{}", '{"a": 1}', '{"a": 1, "b": 2, "z": 3}', '{"m": 7}']
    cases = []
    for p in patches:
        for r in registries:
            missing = unregistered_fixtures(Patch.loads(p), FixtureRegistry.loads(r))
            cases.append({"patch": p, "registry": r, "missing": missing})
    return {"cases": cases}


def render(data):
    return json.dumps(data, indent=2, sort_keys=True, ensure_ascii=True) + "\n"


def main():
    check = "--check" in sys.argv[1:]
    outputs = {
        "fixtures.json": fixtures_vectors(),
        "patch.json": patch_vectors(),
        "link.json": link_vectors(),
    }
    tools = os.path.dirname(os.path.abspath(__file__))
    for path in sorted(glob.glob(os.path.join(tools, "vectors_*.py"))):
        module = os.path.splitext(os.path.basename(path))[0]
        outputs[module[len("vectors_"):] + ".json"] = importlib.import_module(module).vectors()
    out_dir = os.path.join(ROOT, "vectors")
    stale = []
    for name, data in sorted(outputs.items()):
        path = os.path.join(out_dir, name)
        text = render(data)
        if check:
            try:
                with open(path, encoding="utf-8", newline="") as f:
                    if f.read() == text:
                        continue
            except OSError:
                pass
            stale.append(name)
        else:
            os.makedirs(out_dir, exist_ok=True)
            with open(path, "w", encoding="utf-8", newline="\n") as f:
                f.write(text)
    if stale:
        print("vectors out of date: " + ", ".join(stale)
              + " (run python3 tools/gen_vectors.py)", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
