"""Bounded receive-only PosiStageNet v2 data adapter.

Protocol reference: PosiStageNet v2.02 (2016), pages 2 and 6–9.
No third-party implementation, DMX output or automatic network discovery.
"""
from __future__ import annotations

from dataclasses import dataclass
import ipaddress
import math
import secrets
import socket
import struct
import time

MAX_DATAGRAM = 1500
MAX_PARTS = 64
MAX_BATCH = 128
FRAME_WINDOW = .2
WORLD_LIMIT = 100000


@dataclass(frozen=True)
class PSNConfig:
    port: int
    interface: str
    sender: str
    group: str


def marker_number(marker):
    """Use one unambiguous canonical numeric ID, including zero."""
    if not isinstance(marker, str) or not marker.isascii() or not marker.isdecimal() or len(marker) > 5:
        raise ValueError("PSN marker IDs must be decimal integers from 0 to 65535")
    number = int(marker)
    if str(number) != marker or number > 65535:
        raise ValueError("PSN marker IDs must be decimal integers from 0 to 65535")
    return number


def request(raw):
    if set(raw) != {"token", "port", "protocol", "interface", "sender", "group"} or raw["protocol"] != "psn":
        raise ValueError("invalid PSN receiver settings")
    port = raw["port"]
    if type(port) is not int or not 1024 <= port <= 65535:
        raise ValueError("invalid PSN UDP port")
    addresses = []
    for field in ("interface", "sender"):
        value = raw[field]
        if not isinstance(value, str):
            raise ValueError("select an explicit IPv4 interface and sender")
        addr = ipaddress.IPv4Address(value)
        if addr.is_unspecified or addr.is_multicast or addr.is_reserved:
            raise ValueError("select an explicit unicast IPv4 interface and sender")
        addresses.append(str(addr))
    group = raw["group"]
    if not isinstance(group, str):
        raise ValueError("invalid multicast group")
    if group:
        addr = ipaddress.IPv4Address(group)
        if not addr.is_multicast:
            raise ValueError("PSN group must be multicast, or blank for unicast")
        group = str(addr)
    return PSNConfig(port, *addresses, group)


def chunks(data):
    """Yield a level of exactly bounded, non-padded little-endian chunks."""
    offset = 0
    while offset < len(data):
        if len(data) - offset < 4:
            raise ValueError("truncated PSN chunk header")
        kind, packed = struct.unpack_from("<HH", data, offset)
        offset += 4
        size = packed & 0x7fff
        end = offset + size
        if end > len(data):
            raise ValueError("truncated PSN chunk payload")
        yield kind, bool(packed & 0x8000), data[offset:end]
        offset = end


def read_data(raw):
    """Parse v2 position/status fields, skipping unfamiliar chunks."""
    if not 4 <= len(raw) <= MAX_DATAGRAM:
        raise ValueError("PSN datagram size")
    roots = list(chunks(raw))
    if len(roots) != 1:
        raise ValueError("expected one PSN root")
    kind, nested, payload = roots[0]
    # INFO and future packet types are never data heartbeats.
    if kind != 0x6755:
        return None
    if not nested:
        raise ValueError("PSN data root must be nested")
    header, trackers = None, None
    for kind, nested, body in chunks(payload):
        if kind == 0:
            if nested or header is not None or len(body) < 12:
                raise ValueError("invalid PSN data header")
            timestamp, major, _minor, frame, total = struct.unpack_from("<QBBBB", body)
            if major != 2 or not 1 <= total <= MAX_PARTS:
                raise ValueError("unsupported PSN version or frame size")
            header = timestamp, frame, total
        elif kind == 1:
            if not nested or trackers is not None:
                raise ValueError("invalid PSN tracker list")
            trackers = {}
            for marker, nested, fields in chunks(body):
                if not nested or marker in trackers:
                    raise ValueError("invalid or duplicate PSN tracker")
                position, validity = None, None
                for field, nested, value in chunks(fields):
                    if field == 0:
                        if nested or position is not None or len(value) < 12:
                            raise ValueError("invalid PSN position")
                        position = struct.unpack_from("<fff", value)
                    elif field == 3:
                        if nested or validity is not None or len(value) < 4:
                            raise ValueError("invalid PSN validity")
                        validity, = struct.unpack_from("<f", value)
                if (position is None or any(not math.isfinite(v) or abs(v) > WORLD_LIMIT for v in position)
                        or validity is not None and (not math.isfinite(validity) or not 0 < validity <= 1)):
                    position = None
                trackers[marker] = position
    if header is None or trackers is None:
        raise ValueError("missing PSN header or tracker list")
    return (*header, trackers)


class PSNFrames:
    """One explicit sender, monotonic server time and complete frame snapshots.

    Sequence numbers for the existing plugin lease are generated only for
    complete PSN frames. An incomplete frame cannot revive the lease.
    """
    def __init__(self, token, sender, ids, publisher=None):
        self.ids = tuple((marker, marker_number(marker)) for marker in ids)
        self.token, self.sender = token, sender
        self.publisher = publisher or secrets.token_hex(16)
        self.owner = None
        self.sequence = -1
        self.last_timestamp = -1
        self.last_frame = None
        self.pending = None

    @staticmethod
    def newer(frame, old):
        return old is None or 0 < (frame - old) % 256 < 128

    def discard(self):
        if self.pending is not None:
            frame, _, _, packets, _, latest = self.pending
            self.last_timestamp = max(self.last_timestamp, latest)
            self.last_frame = frame
        self.pending = None

    def feed(self, raw, address, now):
        if address[0] != self.sender or self.owner is not None and address != self.owner:
            return None
        try:
            parsed = read_data(raw)
        except (ValueError, struct.error):
            return None
        if parsed is None:
            return None
        timestamp, frame, total, trackers = parsed
        if self.pending is not None and now - self.pending[2] >= FRAME_WINDOW:
            self.discard()
        if timestamp <= self.last_timestamp or not self.newer(frame, self.last_frame):
            return None
        self.owner = address
        if self.pending is not None and frame != self.pending[0]:
            if not self.newer(frame, self.pending[0]) or timestamp <= self.pending[5]:
                return None
            self.discard()
        if self.pending is None:
            self.pending = (frame, total, now, set(), {}, timestamp)
        frame, expected, first, packets, positions, latest = self.pending
        if total != expected or raw in packets:
            return None
        if set(positions).intersection(trackers):
            # Two parts disagree on a tracker or contain a repeated tracker;
            # never merge that frame or pretend it is fresh.
            self.discard()
            return None
        packets.add(raw)
        positions.update(trackers)
        self.pending = (frame, expected, first, packets, positions, max(timestamp, latest))
        if len(packets) != expected:
            return None
        self.discard()
        self.sequence += 1
        # The lease rejects a missing, invalid or hidden selected marker,
        # immediately releasing any owned values on an active source.
        rows = [[marker, *positions[number]] for marker, number in self.ids
                if positions.get(number) is not None]
        return {"token": self.token, "publisher": self.publisher,
                "seq": self.sequence, "places": rows}


class PSNReceiver:
    """Join one configured multicast group/intf, or bind explicit unicast."""
    def __init__(self, config, token, ids):
        self.frames = PSNFrames(token, config.sender, ids)
        self.socket = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        try:
            self.socket.setblocking(False)
            self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 256 * 1024)
            if config.group:
                self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                # Binding the multicast group itself avoids accepting data
                # addressed to other groups sharing a UDP port. Windows uses
                # a wildcard bind for IPv4 multicast membership instead.
                import sys
                self.socket.bind(("" if sys.platform == "win32" else config.group, config.port))
                self.socket.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP,
                                       socket.inet_aton(config.group) + socket.inet_aton(config.interface))
            else:
                self.socket.bind((config.interface, config.port))
        except OSError:
            self.close()
            raise

    def poll(self):
        result = []
        for _ in range(MAX_BATCH):
            try:
                raw, address = self.socket.recvfrom(MAX_DATAGRAM + 1)
            except BlockingIOError:
                return result
            frame = self.frames.feed(raw, address, time.monotonic())
            if frame is not None:
                result.append(frame)
        raise ValueError("PSN input overloaded")

    def close(self):
        self.socket.close()


def data_packet(places, frame, timestamp):
    """One bounded PosiStageNet 2.02 position snapshot, in metres."""
    def chunk(tag, payload, nested=False):
        return struct.pack("<HH",tag,len(payload)|(0x8000 if nested else 0))+payload

    if not 1 <= len(places) <= 24:
        raise ValueError("Choose 1–24 desk positions")
    rows = bytearray()
    for name, point in places.items():
        if len(point)!=3 or any(not math.isfinite(x) or abs(x)>WORLD_LIMIT for x in point):
            raise ValueError("Invalid desk position")
        rows.extend(chunk(marker_number(name),chunk(0,struct.pack("<fff",*point)),True))
    head = chunk(0,struct.pack("<QBBBB",timestamp,2,2,frame%256,1))
    return chunk(0x6755,head+chunk(1,rows,True),True)


class Sender:
    """The input consists only of the independently leased desk geometry."""
    def __init__(self):
        self.socket = None
        self.endpoint = None
        self.sequence = 0

    def close(self):
        if self.socket:
            self.socket.close()
        self.socket = self.endpoint = None

    def step(self, raw, token, desk, external, sending):
        if (sending is not True or not desk or not isinstance(raw,dict)
                or raw.get("token") != token or raw.get("enabled") is not True):
            self.close()
            return False
        try:
            interface = ipaddress.IPv4Address(raw.get("interface",""))
            dest = ipaddress.IPv4Address(raw.get("destination",""))
            port = raw.get("port")
            if (interface.is_unspecified or interface.is_multicast or interface.is_reserved
                    or dest.is_unspecified or dest.is_reserved
                    or type(port) is not int or not 1024<=port<=65535):
                raise ValueError("Invalid output endpoint")
            ids = raw.get("markers")
            if not isinstance(ids,dict) or not ids or not set(ids)<=desk.keys() or set(ids)&set(external):
                raise ValueError("Only desk geometry may be sent")
            points = {marker:desk[unit] for unit,marker in ids.items()}
            if len(points)!=len(ids):
                raise ValueError("Duplicate output marker")
            packet = data_packet(points,self.sequence,time.monotonic_ns()//1000)
            endpoint = (str(interface),str(dest),port)
            if self.endpoint != endpoint:
                self.close()
                self.socket = socket.socket(socket.AF_INET,socket.SOCK_DGRAM)
                self.socket.setblocking(False)
                self.socket.bind((str(interface),0))
                if dest.is_multicast:
                    self.socket.setsockopt(socket.IPPROTO_IP,socket.IP_MULTICAST_IF,interface.packed)
                    self.socket.setsockopt(socket.IPPROTO_IP,socket.IP_MULTICAST_TTL,1)
                self.endpoint = endpoint
            self.socket.sendto(packet,endpoint[1:])
            self.sequence += 1
            return True
        except (ValueError,TypeError,OSError):
            self.close()
            return False
