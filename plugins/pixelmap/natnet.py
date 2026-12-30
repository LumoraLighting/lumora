"""OptiTrack NatNet 3.1 FrameOfMocapData, rigid bodies only, no SDK."""
from dataclasses import dataclass
import math
import secrets
import struct

if __package__:
    from . import psn
else:
    import psn


@dataclass(frozen=True)
class Config(psn.PSNConfig):
    protocol = "natnet"


def request(raw):
    base = dict(raw)
    if base.pop("version",None) != "3.1":
        raise ValueError("Select NatNet bitstream 3.1")
    base["protocol"] = "psn"
    return Config(**vars(psn.request(base)))


def parse(data, version):
    if version != "3.1" or len(data)<58:
        raise ValueError("Unsupported or short frame")
    kind,length,number,sets,loose,count = struct.unpack_from("<HHIiii",data)
    if (kind!=7 or length!=len(data)-4 or sets or loose or not 0<=count<=1024
            or len(data)!=20+38*count+62):
        raise ValueError("Expected rigid bodies only")
    points = {}
    seen = set()
    offset = 20
    for _ in range(count):
        marker,*fields,flags = struct.unpack_from("<i8fH",data,offset)
        offset += 38
        if marker in seen or marker<0 or not all(map(math.isfinite,fields)):
            raise ValueError("Invalid rigid body")
        seen.add(marker)
        if flags&1 and max(map(abs,fields[:3]))<=psn.WORLD_LIMIT:
            points[str(marker)] = fields[:3]
    # Skeletons, labelled markers, force plates and device data must be off.
    if any(struct.unpack_from("<4I",data,offset)) or data[-4:]!=bytes(4):
        raise ValueError("Unexpected frame sections")
    return number,points


class Receiver(psn.PSNReceiver):
    def __init__(self,config,token,ids):
        super().__init__(config,token,ids)
        self.ids = tuple(ids)
        self.sender = config.sender
        self.token = token
        self.publisher = secrets.token_hex(16)
        self.number = None
        self.seq = 0

    def feed(self,data,address):
        if address[0]!=self.sender:
            return None
        try:
            number,points = parse(data,"3.1")
        except ValueError:
            return None
        if self.number is not None and not 0 < (number-self.number)%2**32 < 2**31:
            return None
        self.number = number
        self.seq += 1
        if not all(name in points for name in self.ids):
            return None
        return dict(token=self.token,publisher=self.publisher,seq=self.seq,
                    places=[[name,*points[name]] for name in self.ids])

    def poll(self):
        rows = []
        for _ in range(32):
            try:
                packet,address = self.socket.recvfrom(65535)
            except BlockingIOError:
                return rows
            frame = self.feed(packet,address)
            if frame:
                rows.append(frame)
        raise ValueError("NatNet input overloaded")
