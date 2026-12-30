"""Bounded TLS render-shard protocol; the coordinator alone owns fixture output.

Numeric IPv4 endpoints, explicit pinned certificates and per-worker pairing
secrets. No engine connection on a worker; no fixture IDs or DMX addresses on
this protocol. Every result must belong to the same complete frame.
"""
from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor, wait
from dataclasses import dataclass, field
import hashlib
import hmac
import ipaddress
import json
import math
import secrets
import socket
import ssl
import struct
import time
from threading import Lock

if __package__:
    from .media_ingest import MAX_BYTES, MAX_SIDE, validate_frame
else:
    from media_ingest import MAX_BYTES, MAX_SIDE, validate_frame

VERSION = 1
MAX_WORKERS = 16
MAX_PIXELS = 4096
MAX_SHARD = 1024
MAX_HEADER = 128 * 1024
POINT = struct.Struct("!3dBB")
COLOUR = struct.Struct("!4d")
PREFIX = struct.Struct("!II")
MAX_BODY = MAX_BYTES + MAX_SHARD * POINT.size
SETUP_TIMEOUT = 4.
FRAME_TIMEOUT = .25
IDLE_TIMEOUT = 5.
MAX_SEQ = 2**53-1


def hex_value(value, length):
    if not isinstance(value, str) or len(value) != length or any(c not in "0123456789abcdef" for c in value):
        raise ValueError("invalid distributed capability/fingerprint")
    return value


def address(value):
    if not isinstance(value, str):
        raise ValueError("expected explicit IPv4 address")
    ip = ipaddress.IPv4Address(value)
    if ip.is_unspecified or ip.is_multicast or int(ip) == 0xffffffff:
        raise ValueError("worker endpoint must be an explicit unicast IPv4 address")
    return str(ip)


def port_number(port):
    if type(port) is not int or not 1024 <= port <= 65535:
        raise ValueError("invalid worker port")
    return port


@dataclass(frozen=True)
class Endpoint:
    address: str
    port: int
    fingerprint: str
    token: str = field(repr=False)


def request(raw, token, count):
    if not isinstance(raw, dict) or raw.get("token") != token:
        return None
    if set(raw) != {"token", "workers"} or not isinstance(raw["workers"], list) or not 2 <= len(raw["workers"]) <= min(MAX_WORKERS, count):
        raise ValueError("distributed rendering needs 2–16 workers with nonempty shards")
    # No worker may receive more pixels than its bounded shard renderer.
    shards(count, len(raw["workers"]))
    endpoints = []
    for value in raw["workers"]:
        if not isinstance(value, dict) or set(value) != {"address", "port", "fingerprint", "token"}:
            raise ValueError("invalid worker configuration")
        endpoints.append(Endpoint(address(value["address"]), port_number(value["port"]),
                                  hex_value(value["fingerprint"], 64), hex_value(value["token"], 64)))
    if len({(e.address,e.port) for e in endpoints}) != len(endpoints):
        raise ValueError("duplicate worker endpoint")
    return tuple(endpoints)


def deadline_left(deadline):
    left = deadline - time.monotonic()
    if left <= 0:
        raise TimeoutError("render deadline expired")
    return left


def read_exact(sock, count, deadline):
    result = bytearray()
    while len(result) < count:
        sock.settimeout(deadline_left(deadline))
        part = sock.recv(min(65536,count-len(result)))
        if not part:
            raise ConnectionError("render peer disconnected")
        result.extend(part)
    return bytes(result)


def send_record(sock, meta, body, deadline):
    header = json.dumps(meta, separators=(",", ":"), allow_nan=False).encode()
    if not 0 < len(header) <= MAX_HEADER or len(body) > MAX_BODY:
        raise ValueError("render record exceeds bound")
    sock.settimeout(deadline_left(deadline))
    sock.sendall(PREFIX.pack(len(header),len(body))+header+body)


def receive_record(sock, deadline):
    h,b = PREFIX.unpack(read_exact(sock,PREFIX.size,deadline))
    if not 0 < h <= MAX_HEADER or b > MAX_BODY:
        raise ValueError("render record exceeds bound")
    def no_constant(_):
        raise ValueError("nonfinite render header")
    def unique(pairs):
        result = dict(pairs)
        if len(result) != len(pairs):
            raise ValueError("duplicate render header field")
        return result
    meta = json.loads(read_exact(sock,h,deadline), parse_constant=no_constant, object_pairs_hook=unique)
    if not isinstance(meta,dict):
        raise ValueError("invalid render record header")
    return meta,read_exact(sock,b,deadline)


def valid_colours(rows, count):
    if len(rows) != count or any(len(row)!=4 or any(not math.isfinite(v) or not 0 <= v <= 1 for v in row) for row in rows):
        raise ValueError("invalid distributed colour result")
    return rows


def shards(count, worker_count):
    if (not 2 <= worker_count <= min(MAX_WORKERS,count) or count > MAX_PIXELS
            or count > worker_count * MAX_SHARD):
        raise ValueError("invalid distributed shard count")
    return tuple((i*count//worker_count,(i+1)*count//worker_count) for i in range(worker_count))


def server_context(cert,key):
    context=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.minimum_version=ssl.TLSVersion.TLSv1_2
    context.load_cert_chain(cert,key)
    return context


def certificate_fingerprint(cert):
    with open(cert,encoding="ascii") as file:
        pem=file.read()
    start=pem.index("-----BEGIN CERTIFICATE-----")
    end=pem.index("-----END CERTIFICATE-----",start)+len("-----END CERTIFICATE-----")
    return hashlib.sha256(ssl.PEM_cert_to_DER_cert(pem[start:end])).hexdigest()


class Client:
    """One pinned TLS connection and immutable shard assignment."""
    def __init__(self, endpoint, start, end):
        self.endpoint=endpoint
        self.start,self.end=start,end
        self.count=end-start
        self.socket=None
        self.lock=Lock()
        self.closed=False
        self.renderer=None
        self.last_source=None

    def connect(self,layers,job,deadline):
        raw=socket.socket(socket.AF_INET,socket.SOCK_STREAM)
        with self.lock:
            if self.closed:
                raw.close()
                raise ConnectionError("worker session closed")
            self.socket=raw
        try:
            raw.setsockopt(socket.IPPROTO_TCP,socket.TCP_NODELAY,1)
            raw.settimeout(deadline_left(deadline))
            raw.connect((self.endpoint.address,self.endpoint.port))
            context=ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
            context.minimum_version=ssl.TLSVersion.TLSv1_2
            # Explicit out-of-band pin is the trust anchor. No credentials or
            # frame bytes are sent until the peer certificate matches exactly.
            context.check_hostname=False
            context.verify_mode=ssl.CERT_NONE
            conn=context.wrap_socket(raw,do_handshake_on_connect=False,server_hostname=None)
            with self.lock:
                if self.closed:
                    conn.close()
                    raise ConnectionError("worker session closed")
                self.socket=conn
            conn.settimeout(deadline_left(deadline));conn.do_handshake()
            fingerprint=hashlib.sha256(conn.getpeercert(binary_form=True)).hexdigest()
            if not hmac.compare_digest(fingerprint,self.endpoint.fingerprint):
                raise ValueError("worker certificate fingerprint mismatch")
            send_record(conn,{"op":"hello","version":VERSION,"token":self.endpoint.token},b"",deadline)
            meta,body=receive_record(conn,deadline)
            if body or set(meta)!={"op","version","renderer"} or meta["op"]!="hello" or meta["version"]!=VERSION or meta["renderer"] not in ("cpu","gpu"):
                raise ValueError("invalid worker greeting")
            self.renderer=meta["renderer"]
            send_record(conn,{"op":"configure","job":job,"count":self.count,"layers":layers},b"",deadline)
            meta,body=receive_record(conn,deadline)
            if body or meta!={"op":"configured","job":job,"count":self.count}:
                raise ValueError("worker did not acknowledge shard")
            return self.renderer
        except Exception:
            self.close()
            raise

    def compose(self,positions,linear,seconds,source,job,sequence,deadline):
        body=b"".join(POINT.pack(*xyz,int(inside),int(flag)) for (xyz,inside),flag in
                      zip(positions[self.start:self.end],linear[self.start:self.end]))
        meta={"op":"frame","job":job,"sequence":sequence,"seconds":seconds,"count":self.count}
        if getattr(self,"inputs",None) is not None:
            meta["inputs"] = self.inputs
        if source is None:
            meta["source"]="none"
        elif source==self.last_source:
            meta["source"]="same"
        else:
            w,h,raw=validate_frame(source)
            meta.update(source="new",width=w,height=h)
            body+=raw
        send_record(self.socket,meta,body,deadline)
        answer,raw=receive_record(self.socket,deadline)
        if answer!={"op":"result","job":job,"sequence":sequence,"count":self.count} or len(raw)!=self.count*COLOUR.size:
            raise ValueError("worker response is stale, incomplete or belongs to another frame")
        rows=valid_colours(tuple(struct.iter_unpack(COLOUR.format,raw)),self.count)
        self.last_source=source
        return rows

    def close(self):
        with self.lock:
            self.closed=True
            sock,self.socket=self.socket,None
        self.last_source=None
        if sock is not None:
            try:sock.shutdown(socket.SHUT_RDWR)
            except OSError:pass
            sock.close()


class Coordinator:
    def __init__(self, setup_timeout=SETUP_TIMEOUT, frame_timeout=FRAME_TIMEOUT, client_factory=Client):
        self.setup_timeout=setup_timeout
        self.frame_timeout=frame_timeout
        self.client_factory=client_factory
        self.clients=[]
        self.pool=None
        self.job=None
        self.sequence=0
        self.count=0
        self.last_ms=None

    def _parallel(self,fn,deadline):
        futures=[self.pool.submit(fn,client) for client in self.clients]
        _,pending=wait(futures,timeout=deadline_left(deadline))
        if pending:
            raise TimeoutError("distributed frame deadline expired")
        # Preserve shard order, not network completion order.
        results=[f.result() for f in futures]
        deadline_left(deadline)
        return results

    def configure(self,endpoints,layers,count,allow_gpu=True):
        if self.pool is not None:
            raise ValueError("distributed session already configured")
        self.job=secrets.token_hex(16)
        self.count=count
        self.clients=[self.client_factory(e,*span) for e,span in zip(endpoints,shards(count,len(endpoints)))]
        self.pool=ThreadPoolExecutor(max_workers=len(self.clients),thread_name_prefix="pixel-shard")
        try:
            deadline=time.monotonic()+self.setup_timeout
            backends=self._parallel(lambda c:c.connect(layers,self.job,deadline),deadline)
            if not allow_gpu and "gpu" in backends:
                raise ValueError("gamma below 1 requires all CPU workers")
        except Exception:
            self.close()
            raise

    def compose(self,positions,linear,seconds,source):
        if self.pool is None or len(positions)!=self.count or len(linear)!=self.count or self.sequence>MAX_SEQ:
            raise ValueError("distributed session is not ready")
        start=time.monotonic();deadline=start+self.frame_timeout
        try:
            if hasattr(self,"inputs"):
                for client in self.clients:
                    client.inputs = self.inputs
            result=self._parallel(lambda c:c.compose(positions,linear,seconds,source,self.job,self.sequence,deadline),deadline)
            combined=valid_colours(tuple(row for shard in result for row in shard),self.count)
            deadline_left(deadline)
            self.sequence+=1
            self.last_ms=round((time.monotonic()-start)*1000,2)
            return combined
        except Exception:
            self.close()
            raise

    def status(self):
        return [{"address":c.endpoint.address,"port":c.endpoint.port,"pixels":c.count,"renderer":c.renderer} for c in self.clients]

    def close(self):
        clients,self.clients=self.clients,[]
        for client in clients:
            client.close()
        pool,self.pool=self.pool,None
        if pool is not None:
            pool.shutdown(wait=False,cancel_futures=True)
