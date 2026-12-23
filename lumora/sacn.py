"""Offline sACN (ANSI E1.31) data packet encoding. No sockets, no output.

Layout follows ANSI E1.31-2018. It was not checked against the published
standard text, but output matched the independent PyPI package sacn 1.11.0
byte for byte on 500 random packets.
"""

PACKET_SIZE = 638
UNIVERSE_SIZE = 512


def _int(value, name, lo, hi):
    if type(value) is not int:
        raise ValueError(name + " must be an integer")
    if not lo <= value <= hi:
        raise ValueError("%s must be %d..%d" % (name, lo, hi))
    return value


def multicast_address(universe):
    """Standard multicast group for a universe: 239.255.<hi>.<lo>."""
    _int(universe, "universe", 1, 63999)
    return "239.255.%d.%d" % (universe >> 8, universe & 0xFF)


def encode_data_packet(universe, data, cid, source_name, priority=100,
                       sequence=0, options=0):
    """Encode one 512-slot frame as a 638-byte E1.31 data packet."""
    _int(universe, "universe", 1, 63999)
    _int(priority, "priority", 0, 200)
    _int(sequence, "sequence", 0, 255)
    _int(options, "options", 0, 255)
    if not isinstance(cid, (bytes, bytearray)) or len(cid) != 16:
        raise ValueError("cid must be 16 bytes")
    if not isinstance(data, (bytes, bytearray)) or len(data) != UNIVERSE_SIZE:
        raise ValueError("data must be exactly 512 bytes")
    if not isinstance(source_name, str):
        raise ValueError("source name must be a string")
    name = source_name.encode("utf-8")
    if len(name) > 63:
        raise ValueError("source name must fit 63 UTF-8 bytes plus null")

    def flen(offset):  # flags (0x7) + PDU length counted from offset
        return (0x7000 | (PACKET_SIZE - offset)).to_bytes(2, "big")

    return b"".join([
        b"\x00\x10", b"\x00\x00", b"ASC-E1.17\x00\x00\x00",
        flen(16), (4).to_bytes(4, "big"), bytes(cid),
        flen(38), (2).to_bytes(4, "big"),
        name.ljust(64, b"\x00"),
        bytes([priority]), b"\x00\x00", bytes([sequence, options]),
        universe.to_bytes(2, "big"),
        flen(115), b"\x02", b"\xa1", b"\x00\x00", b"\x00\x01",
        (513).to_bytes(2, "big"), b"\x00", bytes(data),
    ])
