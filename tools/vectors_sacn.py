"""Shared vectors for lumora.sacn. Packets are hex strings."""
from lumora.sacn import encode_data_packet, multicast_address

ERRORS = (ValueError, KeyError, TypeError, AttributeError)

CID = "00112233445566778899aabbccddeeff"


def attempt(fn):
    try:
        return {"ok": fn()}
    except ERRORS:
        return {"error": True}


def vectors():
    ramp = bytes(range(256)) * 2
    datas = {"zero": bytes(512), "ramp": ramp, "full": b"\xff" * 512,
             "short": bytes(511), "long": bytes(513), "empty": b""}
    base = {"universe": 1, "data": "zero", "cid": CID, "name": "Lumora",
            "priority": 100, "sequence": 0, "options": 0}
    variants = [
        {}, {"data": "ramp", "universe": 0x1234, "sequence": 7, "options": 3},
        {"data": "full", "universe": 63999, "priority": 200, "sequence": 255,
         "options": 255},
        {"universe": 256}, {"priority": 0}, {"name": ""}, {"name": "a" * 63},
        {"name": "a" * 64}, {"name": "é" * 31}, {"name": "é" * 32},
        {"name": "\U0001f600" * 15}, {"name": "\U0001f600" * 16},
        {"name": "a\x00b"},
        {"universe": 0}, {"universe": 64000}, {"universe": -1},
        {"universe": True}, {"universe": 1.0}, {"universe": "1"},
        {"universe": None},
        {"priority": 201}, {"priority": -1}, {"priority": True},
        {"sequence": 256}, {"sequence": -1}, {"sequence": 1.5},
        {"options": 256}, {"options": -1}, {"options": False},
        {"cid": CID[:-2]}, {"cid": CID + "00"}, {"cid": ""}, {"cid": None},
        {"data": "short"}, {"data": "long"}, {"data": "empty"},
        {"name": 5}, {"name": None},
    ]
    cases = []
    for v in variants:
        case = dict(base, **v)

        def run(c=case):
            cid = None if c["cid"] is None else bytes.fromhex(c["cid"])
            return encode_data_packet(
                c["universe"], datas[c["data"]], cid, c["name"],
                c["priority"], c["sequence"], c["options"]).hex()
        cases.append({"input": case, **attempt(run)})
    mcast = [
        {"universe": u, **attempt(lambda u=u: multicast_address(u))}
        for u in [1, 255, 256, 257, 63999, 0, 64000, -1, True, 1.0, "1", None]
    ]
    return {"data": {k: v.hex() for k, v in datas.items()},
            "packets": cases, "multicast": mcast}
