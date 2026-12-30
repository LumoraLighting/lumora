"""Receive OSC position messages on one explicitly selected interface."""
from dataclasses import dataclass
import math
import re
import secrets
import socket
import struct
import time

if __package__:
    from . import psn
else:
    import psn


@dataclass(frozen=True)
class Config(psn.PSNConfig):
    pattern: str
    protocol = "osc"


def request(raw):
    base = dict(raw)
    pattern = base.pop("pattern",None)
    if (not isinstance(pattern,str) or len(pattern)>128 or not pattern.startswith("/")
            or pattern.split("/").count("{id}") != 1
            or not re.fullmatch(r"/(?:[A-Za-z0-9._:-]+/)*\{id\}(?:/[A-Za-z0-9._:-]+)*",pattern)):
        raise ValueError("Choose one OSC {id} path component")
    base["protocol"] = "psn"
    endpoint = psn.request(base)
    if endpoint.group:
        raise ValueError("OSC requires unicast")
    return Config(**vars(endpoint),pattern=pattern)


def string(raw,offset):
    end = raw.index(b"\0",offset)
    after = (end+4)&~3
    if after>len(raw) or any(raw[end:after]):
        raise ValueError("Bad OSC padding")
    return raw[offset:end].decode("ascii"),after


class Frames:
    def __init__(self,config,token,ids):
        self.sender = config.sender
        self.names = {config.pattern.replace("{id}",m):m for m in ids}
        self.token,self.publisher = token,secrets.token_hex(16)
        self.sequence = 0
        self.pending = {}

    def feed(self,raw,address,now):
        if address[0]!=self.sender or len(raw)>1500:
            return None
        try:
            path,at = string(raw,0)
            types,at = string(raw,at)
            if path not in self.names or types not in (",fff",",ddd",",iii"):
                return None
            point = struct.unpack(">"+types[1:],raw[at:])
        except (ValueError,struct.error):
            return None
        if not all(math.isfinite(x) and abs(x)<=psn.WORLD_LIMIT for x in point):
            return None
        self.pending[path] = (now,point)
        if any(name not in self.pending or now-self.pending[name][0]>.2 for name in self.names):
            return None
        rows = [[m,*self.pending[name][1]] for name,m in self.names.items()]
        self.pending.clear()
        self.sequence += 1
        return dict(token=self.token,publisher=self.publisher,seq=self.sequence,places=rows)


class Receiver:
    def __init__(self,config,token,ids):
        self.frames = Frames(config,token,ids)
        self.socket = socket.socket(socket.AF_INET,socket.SOCK_DGRAM)
        try:
            self.socket.setblocking(False)
            self.socket.bind((config.interface,config.port))
        except OSError:
            self.close()
            raise

    def poll(self):
        rows = []
        for _ in range(128):
            try:
                raw,address = self.socket.recvfrom(1501)
            except BlockingIOError:
                return rows
            frame = self.frames.feed(raw,address,time.monotonic())
            if frame:
                rows.append(frame)
        raise ValueError("OSC input overloaded")

    def close(self):
        self.socket.close()
