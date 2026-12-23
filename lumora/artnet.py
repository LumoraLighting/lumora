"""Offline Art-Net ArtDmx encoding. Pure functions: no sockets, no I/O."""

ARTNET_ID = b"Art-Net\x00"
OP_DMX = 0x5000
PROTOCOL_VERSION = 14
PACKET_LENGTH = 530


def universe_to_port_address(universe, offset=1):
    """Convert a Lumora universe (counted from 1) to an Art-Net port address.

    The offset is explicit: port_address = universe - offset.
    """
    _int(universe, "universe")
    _int(offset, "offset")
    port = universe - offset
    if not 0 <= port <= 0x7FFF:
        raise ValueError("port address out of range 0..32767: %d" % port)
    return port


def encode_artdmx(data, port_address, sequence=0, physical=0):
    """Encode one 512-byte frame as a 530-byte ArtDmx packet."""
    _int(port_address, "port_address")
    _int(sequence, "sequence")
    _int(physical, "physical")
    if not isinstance(data, (bytes, bytearray)):
        raise TypeError("data must be bytes")
    if len(data) != 512:
        raise ValueError("data must be exactly 512 bytes")
    if not 0 <= port_address <= 0x7FFF:
        raise ValueError("port_address out of range 0..32767")
    if not 0 <= sequence <= 255:
        raise ValueError("sequence out of range 0..255")
    if not 0 <= physical <= 255:
        raise ValueError("physical out of range 0..255")
    return (
        ARTNET_ID
        + OP_DMX.to_bytes(2, "little")
        + PROTOCOL_VERSION.to_bytes(2, "big")
        + bytes([sequence, physical])
        + port_address.to_bytes(2, "little")
        + (512).to_bytes(2, "big")
        + bytes(data)
    )


def _int(v, name):
    if isinstance(v, bool) or not isinstance(v, int):
        raise TypeError("%s must be an int" % name)
