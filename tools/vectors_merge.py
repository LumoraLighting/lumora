"""Shared vectors for lumora/merge.py (see tools/gen_vectors.py)."""
from lumora.merge import Merger

ERRORS = (ValueError, KeyError, TypeError, AttributeError)


def rows(resolved):
    return [[f, a, v, s] for (f, a), (v, s) in sorted(resolved.items())]


def run_op(m, op, resolved):
    name = op[0]
    if name == "mode":
        m.set_mode(op[1], op[2])
    elif name == "source":
        m.add_source(op[1], op[2])
    elif name == "set":
        m.set_value(op[1], op[2], op[3], op[4], op[5])
    elif name == "clear":
        m.clear_value(op[1], op[2], op[3])
    elif name == "prog":
        m.set_programmer(op[1], op[2], op[3])
    elif name == "clearprog":
        m.clear_programmer(op[1], op[2])
    elif name == "resolve":
        resolved.append(rows(m.resolve()))
    else:
        raise AssertionError(name)


def scenario(ops):
    """Run every op; failed ops are recorded by index and the run continues."""
    m = Merger()
    failed, resolved = [], []
    for i, op in enumerate(ops):
        try:
            run_op(m, op, resolved)
        except ERRORS:
            failed.append(i)
    return {"failed": failed, "resolved": resolved, "final": rows(m.resolve())}


def vectors():
    two = [["source", "a", 1], ["source", "b", 1]]
    scenarios = [
        [],
        # htp is the default: highest value, then smallest source id
        two + [["set", "a", "f", "dim", 10, 0], ["set", "b", "f", "dim", 20, 0]],
        two + [["set", "b", "f", "dim", 10, 0], ["set", "a", "f", "dim", 10, 0]],
        two + [["set", "a", "f", "dim", 10, 0], ["set", "b", "f", "dim", 10, 0]],
        # lowest
        two + [["mode", "dim", "lowest"], ["set", "a", "f", "dim", 10, 0],
               ["set", "b", "f", "dim", 20, 0]],
        two + [["mode", "dim", "lowest"], ["set", "b", "f", "dim", 5, 0],
               ["set", "a", "f", "dim", 5, 0]],
        # ltp: highest activation counter, ties to smallest id
        two + [["mode", "dim", "ltp"], ["set", "a", "f", "dim", 10, 1],
               ["set", "b", "f", "dim", 20, 2]],
        two + [["mode", "dim", "ltp"], ["set", "a", "f", "dim", 10, 2],
               ["set", "b", "f", "dim", 20, 1]],
        two + [["mode", "dim", "ltp"], ["set", "b", "f", "dim", 10, 3],
               ["set", "a", "f", "dim", 20, 3]],
        two + [["mode", "dim", "ltp"], ["set", "a", "f", "dim", 10, -5],
               ["set", "b", "f", "dim", 20, -6]],
        # activation does not matter for htp / lowest
        two + [["set", "a", "f", "dim", 10, 9], ["set", "b", "f", "dim", 20, 1]],
        # mode is per attribute, applied lazily at resolve
        two + [["set", "a", "f", "dim", 10, 0], ["set", "b", "f", "dim", 20, 0],
               ["set", "a", "f", "pan", 10, 0], ["set", "b", "f", "pan", 20, 0],
               ["resolve"], ["mode", "pan", "lowest"], ["resolve"],
               ["mode", "pan", "htp"], ["resolve"]],
        # priority beats mode and value
        [["source", "lo", 1], ["source", "hi", 5], ["set", "lo", "f", "dim", 65535, 0],
         ["set", "hi", "f", "dim", 0, 0]],
        [["source", "lo", -3], ["source", "hi", -1], ["mode", "dim", "lowest"],
         ["set", "lo", "f", "dim", 0, 0], ["set", "hi", "f", "dim", 9, 0]],
        # changing a source priority afterwards re-ranks existing values
        [["source", "a", 1], ["source", "b", 2], ["set", "a", "f", "dim", 1, 0],
         ["set", "b", "f", "dim", 2, 0], ["resolve"], ["source", "a", 3], ["resolve"]],
        # three equal-priority sources, one lower
        [["source", "c", 1], ["source", "b", 1], ["source", "a", 0], ["source", "d", 1],
         ["set", "a", "f", "dim", 99, 0], ["set", "b", "f", "dim", 7, 0],
         ["set", "c", "f", "dim", 7, 0], ["set", "d", "f", "dim", 6, 0]],
        # unicode source ids order by code point
        [["source", "é", 1], ["source", "z", 1], ["source", "\U0001f600", 1],
         ["source", "￮", 1], ["set", "é", "f", "dim", 1, 0],
         ["set", "z", "f", "dim", 1, 0], ["set", "\U0001f600", "f", "dim", 1, 0],
         ["set", "￮", "f", "dim", 1, 0]],
        [["source", "\U0001f600", 1], ["source", "￮", 1],
         ["set", "\U0001f600", "f", "dim", 1, 0], ["set", "￮", "f", "dim", 1, 0]],
        # programmer overrides everything and is cleared selectively
        two + [["set", "a", "f", "dim", 10, 0], ["prog", "f", "dim", 0], ["prog", "g", "dim", 5],
               ["prog", "f", "pan", 6], ["resolve"], ["clearprog", "f", "dim"], ["resolve"],
               ["clearprog", "f", None], ["resolve"], ["clearprog", None, "dim"], ["resolve"],
               ["clearprog", None, None]],
        two + [["prog", "f", "dim", 1], ["prog", "g", "dim", 2], ["prog", "f", "pan", 3],
               ["clearprog", "f", "pan"], ["resolve"], ["clearprog", "zz", None],
               ["clearprog", None, "zz"], ["clearprog", "", ""], ["resolve"]],
        two + [["prog", "f", "dim", 1], ["prog", "f", "dim", 2]],
        # clear_value drops a source and then the key
        two + [["set", "a", "f", "dim", 10, 0], ["set", "b", "f", "dim", 20, 0], ["resolve"],
               ["clear", "b", "f", "dim"], ["resolve"], ["clear", "b", "f", "dim"],
               ["clear", "a", "f", "dim"], ["resolve"], ["clear", "zz", "q", "q"]],
        # values remain (and resolve) for known sources only
        [["set", "a", "f", "dim", 1, 0], ["source", "a", 1], ["set", "a", "f", "dim", 1, 0]],
        # replacing a source's own value
        two + [["set", "a", "f", "dim", 10, 1], ["set", "a", "f", "dim", 3, 2]],
        # errors
        [["mode", "", "htp"], ["mode", "dim", "HTP"], ["mode", "dim", "avg"],
         ["mode", "dim", None], ["mode", 1, "htp"], ["mode", "dim", ["htp"]]],
        [["source", "", 1], ["source", "programmer", 1], ["source", "a", True],
         ["source", "b", 1.5], ["source", "c", "1"], ["source", "d", None],
         ["source", 1, 1], ["source", "Programmer", 1], ["source", "e", 2 ** 62]],
        two + [["set", "zz", "f", "dim", 1, 0], ["set", "a", "", "dim", 1, 0],
               ["set", "a", "f", "", 1, 0], ["set", "a", "f", "dim", 65536, 0],
               ["set", "a", "f", "dim", -1, 0], ["set", "a", "f", "dim", True, 0],
               ["set", "a", "f", "dim", 1.0, 0], ["set", "a", "f", "dim", "1", 0],
               ["set", "a", "f", "dim", None, 0], ["set", "a", "f", "dim", 1, True],
               ["set", "a", "f", "dim", 1, 1.5], ["set", "a", "f", "dim", 1, None],
               ["set", "a", 1, "dim", 1, 0], ["set", "a", "f", 1, 1, 0],
               ["set", "a", "f", "dim", 65535, 0], ["set", "b", "f", "dim", 0, -2 ** 62]],
        two + [["prog", "", "dim", 1], ["prog", "f", "", 1], ["prog", "f", "dim", 65536],
               ["prog", "f", "dim", -1], ["prog", "f", "dim", True], ["prog", "f", "dim", 1.5],
               ["prog", "f", "dim", None], ["prog", 1, "dim", 1], ["prog", "f", "dim", 65535]],
        # insertion order of sources and values does not change the result
        [["source", "m", 1], ["source", "k", 1], ["source", "z", 1], ["source", "a", 1],
         ["set", "z", "f", "dim", 5, 0], ["set", "m", "f", "dim", 5, 0],
         ["set", "a", "g", "dim", 5, 0], ["set", "k", "f", "dim", 5, 0],
         ["set", "k", "g", "dim", 5, 0]],
        [["source", "a", 1], ["source", "z", 1], ["source", "k", 1], ["source", "m", 1],
         ["set", "k", "g", "dim", 5, 0], ["set", "k", "f", "dim", 5, 0],
         ["set", "a", "g", "dim", 5, 0], ["set", "m", "f", "dim", 5, 0],
         ["set", "z", "f", "dim", 5, 0]],
    ]
    return {"scenarios": [{"ops": ops, **scenario(ops)} for ops in scenarios]}
