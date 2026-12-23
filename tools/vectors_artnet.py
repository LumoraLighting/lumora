"""Shared vectors for lumora.artnet. Packets are hex strings."""
from lumora.artnet import encode_artdmx, universe_to_port_address

ERRORS = (ValueError, KeyError, TypeError, AttributeError)


def attempt(fn):
    try:
        return {"ok": fn()}
    except ERRORS:
        return {"error": True}


def vectors():
    datas = {"zero": bytes(512), "ramp": bytes(range(256)) * 2,
             "full": b"\xff" * 512, "short": bytes(511), "long": bytes(513),
             "empty": b""}
    base = {"data": "zero", "port": 0, "sequence": 0, "physical": 0}
    variants = [
        {}, {"data": "ramp", "port": 0x1234, "sequence": 7, "physical": 3},
        {"data": "full", "port": 0x7FFF, "sequence": 255, "physical": 255},
        {"port": 1}, {"port": 0x8000}, {"port": -1}, {"port": True},
        {"port": 1.0}, {"port": "1"}, {"port": None},
        {"sequence": 256}, {"sequence": -1}, {"sequence": False},
        {"sequence": 1.5},
        {"physical": 256}, {"physical": -1}, {"physical": True},
        {"data": "short"}, {"data": "long"}, {"data": "empty"},
    ]
    cases = []
    for v in variants:
        case = dict(base, **v)

        def run(c=case):
            return encode_artdmx(datas[c["data"]], c["port"], c["sequence"],
                                 c["physical"]).hex()
        cases.append({"input": case, **attempt(run)})
    ports = []
    for u, off in [(1, 1), (2, 1), (32768, 1), (32769, 1), (0, 1), (0, 0),
                   (5, 0), (5, 5), (5, 6), (-1, 1), (1, -1), (1, 2),
                   (True, 1), (1, True), (1.0, 1), (1, 1.0), ("1", 1),
                   (1, None), (None, 1), (2**70, 1), (1, -2**70)]:
        ports.append({"universe": u, "offset": off,
                      **attempt(lambda u=u, o=off: universe_to_port_address(u, o))})
    return {"data": {k: v.hex() for k, v in datas.items()},
            "packets": cases, "ports": ports}
