"""Experimental, offline indexed 16-bit pixel frames. Not used by live I/O."""
import hashlib
import struct
from types import MappingProxyType

MAX_KEYS = 16384
MAX_KEY_BYTES = 256
# magic/version, kind, connection epoch, dictionary digest, sequence, set/gone counts
HEADER = struct.Struct("!4sB16s32sQHH")
MAGIC = b"LPX1"
FULL, DELTA, RELEASE = 1, 2, 3
WORD = struct.Struct("!H")
ROW = struct.Struct("!HH")
MAX_FRAME = HEADER.size + MAX_KEYS * ROW.size


class Dictionary:
    """Immutable slot order for one negotiated mapping, not a wire registration API."""
    def __init__(self, keys):
        keys = tuple(keys)
        if not 0 < len(keys) <= MAX_KEYS:
            raise ValueError("invalid dictionary size")
        digest = hashlib.sha256()
        for key in keys:
            if not isinstance(key, tuple) or len(key) != 2:
                raise ValueError("invalid key")
            for part in key:
                if not isinstance(part, str):
                    raise ValueError("invalid key")
                raw = part.encode("utf-8")
                if not 0 < len(raw) <= MAX_KEY_BYTES:
                    raise ValueError("invalid key length")
        keys = tuple(sorted(keys))
        if len(set(keys)) != len(keys):
            raise ValueError("duplicate key")
        for key in keys:
            for part in key:
                raw = part.encode("utf-8")
                digest.update(WORD.pack(len(raw)))
                digest.update(raw)
        self._keys = keys
        self._slots = MappingProxyType({key: i for i, key in enumerate(keys)})
        self._digest = digest.digest()

    @property
    def keys(self):
        return self._keys

    @property
    def slots(self):
        return self._slots

    @property
    def digest(self):
        return self._digest


def validate_epoch(epoch):
    if not isinstance(epoch, bytes) or len(epoch) != 16:
        raise ValueError("invalid epoch")


def encode(dictionary, epoch, sequence, new, previous):
    """Encode an existing logical frame relative to the last ACKed ownership map."""
    validate_epoch(epoch)
    if type(sequence) is not int or not 1 <= sequence < 2**64:
        raise ValueError("invalid sequence")
    slots = dictionary.slots
    for frame in (new, previous):
        if len(frame) > len(slots) or any(
            key not in slots or type(value) is not int or not 0 <= value <= 65535
            for key, value in frame.items()
        ):
            raise ValueError("invalid value or dictionary key")
    if not new:
        return HEADER.pack(MAGIC, RELEASE, epoch, dictionary.digest, sequence, 0, 0)
    changed = [(slots[key], value) for key, value in new.items() if previous.get(key) != value]
    gone = [slots[key] for key in previous.keys() - new.keys()]
    if len(new) == len(slots) and 2 * len(slots) <= 4 * len(changed) + 2 * len(gone):
        body = struct.pack(f"!{len(slots)}H", *(new[key] for key in dictionary.keys))
        return HEADER.pack(MAGIC, FULL, epoch, dictionary.digest, sequence, len(slots), 0) + body
    body = b"".join(ROW.pack(*row) for row in sorted(changed))
    body += b"".join(WORD.pack(slot) for slot in sorted(gone))
    return HEADER.pack(MAGIC, DELTA, epoch, dictionary.digest, sequence, len(changed), len(gone)) + body


class Receiver:
    """Offline model: validate whole frame, then swap state. Release is terminal.

    A real receiver must also authenticate and enforce transport deadlines, mixer
    ownership, authorization and disconnect-driven release independently.
    """
    def __init__(self, dictionary, epoch):
        validate_epoch(epoch)
        self.dictionary = dictionary
        self.epoch = epoch
        self.sequence = 0
        self.closed = False
        self._held = {}

    @property
    def held(self):
        return MappingProxyType(self._held)

    def disconnect(self):
        self._held = {}
        self.closed = True

    def apply(self, frame):
        if self.closed or not isinstance(frame, bytes) or not HEADER.size <= len(frame) <= MAX_FRAME:
            raise ValueError("closed receiver or invalid frame length")
        magic, kind, epoch, digest, seq, values, gone = HEADER.unpack_from(frame)
        keys = self.dictionary.keys
        if (magic != MAGIC or epoch != self.epoch or digest != self.dictionary.digest
                or seq != self.sequence + 1 or values + gone > len(keys)):
            raise ValueError("invalid frame identity, sequence or count")
        body = memoryview(frame)[HEADER.size:]
        if kind == RELEASE:
            if values or gone or body:
                raise ValueError("malformed release")
            self.disconnect()
            self.sequence = seq
            return
        if kind == FULL:
            if values != len(keys) or gone or len(body) != 2 * values:
                raise ValueError("malformed full frame")
            candidate = dict(zip(keys, struct.unpack(f"!{values}H", body)))
        elif kind == DELTA:
            if len(body) != 4 * values + 2 * gone:
                raise ValueError("malformed delta")
            candidate = self._held.copy()
            touched = set()
            last = -1
            for slot, value in ROW.iter_unpack(body[:4 * values]):
                if not last < slot < len(keys):
                    raise ValueError("unordered, duplicate or invalid slot")
                candidate[keys[slot]] = value
                touched.add(slot)
                last = slot
            last = -1
            for (slot,) in WORD.iter_unpack(body[4 * values:]):
                if not last < slot < len(keys) or slot in touched or keys[slot] not in self._held:
                    raise ValueError("invalid release slot")
                del candidate[keys[slot]]
                last = slot
            if not candidate:
                raise ValueError("use terminal release for empty ownership")
        else:
            raise ValueError("unknown frame kind")
        self._held = candidate
        self.sequence = seq
