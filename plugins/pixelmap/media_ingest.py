"""Bounded, receive-only local RGBA frame transport for the pixel mapper.

A native bridge can send larger sampled frames without the desk settings limit.
Nothing listens until an operator explicitly starts a session-bound receiver.
"""
from __future__ import annotations

import hmac
import select
import socket
import struct

MAGIC = b"LMP1"
HEADER = struct.Struct("!4s16s16sQHH")
MAX_SIDE = 256
MAX_BYTES = MAX_SIDE * MAX_SIDE * 4
MAX_RECORD = HEADER.size + MAX_BYTES
MAX_READ = 2 * MAX_RECORD
MAX_FRAMES_PER_POLL = 8
CONNECT_TIMEOUT = 1.25
MAX_SEQUENCE = 2**53 - 1


def validate_frame(frame):
    if not isinstance(frame, tuple) or len(frame) != 3:
        raise ValueError("invalid native RGBA frame")
    w, h, raw = frame
    if (type(w) is not int or type(h) is not int or not 1 <= w <= MAX_SIDE
            or not 1 <= h <= MAX_SIDE or not isinstance(raw, bytes) or len(raw) != w*h*4):
        raise ValueError("invalid native RGBA dimensions/byte count")
    return frame


def capability(value):
    if not isinstance(value, str) or len(value) != 32 or any(c not in "0123456789abcdef" for c in value):
        raise ValueError("invalid native media capability")
    return bytes.fromhex(value)


def encode_frame(token, publisher, sequence, frame):
    w, h, raw = validate_frame(frame)
    if type(sequence) is not int or not 0 <= sequence <= MAX_SEQUENCE:
        raise ValueError("invalid native media sequence")
    return HEADER.pack(MAGIC, capability(token), capability(publisher), sequence, w, h) + raw


class Decoder:
    """Strict bounded byte-stream decoder; TCP packet boundaries are irrelevant."""
    def __init__(self, token):
        self.token = capability(token)
        self.buffer = bytearray()
        self.authenticated = False
        self.publisher = None
        self.sequence = -1

    def feed(self, data):
        if len(self.buffer) + len(data) > MAX_RECORD + MAX_READ:
            raise ValueError("native media receive buffer exceeded")
        self.buffer.extend(data)
        frames = []
        consumed = 0
        while len(self.buffer) - consumed >= HEADER.size:
            magic, token, publisher, sequence, w, h = HEADER.unpack_from(self.buffer, consumed)
            if not hmac.compare_digest(token, self.token):
                raise ValueError("native media capability mismatch")
            self.authenticated = True
            if (magic != MAGIC or not 1 <= w <= MAX_SIDE or not 1 <= h <= MAX_SIDE
                    or not self.sequence < sequence <= MAX_SEQUENCE
                    or (self.publisher is not None and self.publisher != publisher)):
                raise ValueError("invalid native media header/sequence/publisher")
            end = consumed + HEADER.size + w*h*4
            if len(self.buffer) < end:
                break
            if len(frames) >= MAX_FRAMES_PER_POLL:
                raise ValueError("native media frame burst exceeded")
            self.publisher, self.sequence = publisher, sequence
            frames.append({"token":token.hex(), "publisher":publisher.hex(), "seq":sequence,
                           "raster":(w,h,bytes(self.buffer[consumed+HEADER.size:end]))})
            consumed = end
        if consumed:
            del self.buffer[:consumed]
        if len(self.buffer) >= MAX_RECORD:
            raise ValueError("native media incomplete record exceeded bound")
        return frames


class Receiver:
    """Exactly one loopback client at a time; latest complete frame only.

    No background thread, no unbounded reads, no automatic reconnect after an
    authenticated source disconnects. The session owns expiry and arming.
    """
    def __init__(self):
        self.socket = None
        self.client = None
        self.decoder = None
        self.token = None
        self.port = None
        self.connected_at = None

    def configure(self, port, token):
        if self.socket is not None:
            if self.port == port and self.token == token:
                return
            raise ValueError("native media receiver must be stopped before reconfiguration")
        if type(port) is not int or not 1024 <= port <= 65535:
            raise ValueError("invalid native media port")
        capability(token)
        listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        try:
            if hasattr(socket, "SO_EXCLUSIVEADDRUSE"):
                listener.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
            else:
                listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            listener.bind(("127.0.0.1", port))
            listener.listen(1)
            listener.setblocking(False)
        except Exception:
            listener.close()
            raise
        self.socket, self.port, self.token = listener, port, token

    def _drop_client(self):
        if self.client is not None:
            self.client.close()
        self.client = self.decoder = self.connected_at = None

    def close(self):
        self._drop_client()
        if self.socket is not None:
            self.socket.close()
        self.socket = self.token = self.port = None

    def poll(self, now):
        if self.socket is None:
            return None
        if self.client is None:
            try:
                self.client, _ = self.socket.accept()
            except BlockingIOError:
                return None
            self.client.setblocking(False)
            self.decoder = Decoder(self.token)
            self.connected_at = now
        try:
            if self.decoder.sequence < 0 and now - self.connected_at >= CONNECT_TIMEOUT:
                raise ValueError("incomplete native media handshake")
            latest = None
            count = received = 0
            while received < MAX_READ:
                try:
                    data = self.client.recv(min(65536, MAX_READ - received))
                except BlockingIOError:
                    break
                if not data:
                    raise ValueError("native media client disconnected")
                received += len(data)
                frames = self.decoder.feed(data)
                count += len(frames)
                if count > MAX_FRAMES_PER_POLL:
                    raise ValueError("native media frame burst exceeded")
                if frames:
                    latest = frames[-1]
            # Never keep an unbounded old-frame backlog alive under the lease.
            if received == MAX_READ and select.select([self.client], [], [], 0)[0]:
                raise ValueError("native media input overloaded")
            return latest
        except (OSError, ValueError):
            authenticated = self.decoder.authenticated
            self._drop_client()
            if authenticated:
                raise ValueError("native media source disconnected, malformed or overloaded") from None
            return None
