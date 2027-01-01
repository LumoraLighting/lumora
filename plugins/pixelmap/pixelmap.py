"""Bounded reference pixel renderer, using only Lumora's plugin protocol.

No DMX sockets, media downloads, or fixture-number based output. Render and
session logic are pure and can be tested without an engine. The plugin may not
output until armed with the token for the current process/configuration/rig.
"""
from __future__ import annotations
from dataclasses import dataclass, replace
import base64
import binascii
import hashlib
import json
from pathlib import Path
import sys
import math
import os
import re
import secrets
import socket
import time

if __package__:
    from . import psn, gpu, media_ingest, distributed, video, shared_video, ndi
else:
    import psn, gpu, media_ingest, distributed, video, shared_video, ndi

if __package__:
    from . import osc_tracking, natnet, nodes
else:
    import osc_tracking, natnet, nodes

MAX_PIXELS = 1024
MAX_PREVIEW = 512
MAX_KEYS = 4096
MAX_DISTRIBUTED_PIXELS = distributed.MAX_PIXELS
MAX_DISTRIBUTED_KEYS = MAX_DISTRIBUTED_PIXELS * 4
DISTRIBUTED_SETTINGS_RESERVE = 2200
MAX_PACKET = 240 * 1024  # each wire line limit is 256 KiB
MAX_BATCH_ROWS = 32768
MAX_BATCH_BYTES = 2 * 1024 * 1024
MAX_LOGICAL_BYTES = 1800 * 1024  # reserve room for all batch headers
BATCH_CHUNK_ROWS = 4096
MAX_LAYERS = 16
MAX_STRIPS = 32
STREAM_SIDE = 16
STREAM_LEASE = 1.25
STREAM_MAPPING_BYTES = 6000
FOLLOW_MAPPING_BYTES = 3000
MAX_FOLLOW = 24
WORLD_LIMIT = 100000
ROLES = ("red", "green", "blue", "white")


def obj(value, allowed, required=()):
    if not isinstance(value, dict) or set(value) - set(allowed) or set(required) - set(value):
        raise ValueError(f"expected object with {', '.join(allowed)}")
    return value


def num(value, low, high):
    if (type(value) not in (int, float) or not low <= value <= high
            or not math.isfinite(value)):
        raise ValueError(f"number must be in {low}..{high}")
    return float(value)


def integer(value, low, high):
    if type(value) is not int or not low <= value <= high:
        raise ValueError(f"integer must be in {low}..{high}")
    return value


def flag(value):
    if type(value) is not bool:
        raise ValueError("a switch must be true or false")
    return value


def array(value, low, high):
    if not isinstance(value, list) or not low <= len(value) <= high:
        raise ValueError(f"expected {low}..{high} entries")
    return value


def vector(value, n, low=0, high=1):
    return tuple(num(v, low, high) for v in array(value, n, n))


def choice(value, options):
    if value not in options:
        raise ValueError(f"expected one of {', '.join(map(str, options))}")
    return value


def clamp(value):
    return max(0.0, min(1.0, value))


@dataclass(frozen=True)
class Pixel:
    unit: str
    cell: int | None
    xyz: tuple
    channels: tuple
    complement: bool
    gamma: float
    max_sum: float
    follow: tuple | None = None
    spectra: tuple | None = None
    inverted: frozenset = frozenset()


@dataclass(frozen=True)
class Layer:
    kind: str
    a: tuple
    b: tuple
    axis: int
    scale: int
    speed: float
    width: float
    opacity: float
    blend: str
    mask: tuple | None
    raster: tuple | None
    source: str = ""
    slot: int = -1
    transform: tuple = ()


@dataclass(frozen=True)
class Plan:
    pixels: tuple
    layers: tuple
    follow_ids: tuple = ()
    external: tuple = ()
    tracking_axes: tuple = (1, 2, 3)
    tracking_offset: tuple = (0., 0., 0.)
    renderer: str = "cpu"
    stream_input: str = "browser"
    loss: str = "all"

    @property
    def desk_ids(self):
        external = {unit for unit, _ in self.external}
        return tuple(unit for unit in self.follow_ids if unit not in external)

    zones: tuple = ()
    on_loss: str = "release"
    fade_seconds: float = 1.
    room: tuple = ((0.,0.,0.),1.)


def channels_for(attributes, inverted, cell):
    """Only unambiguous colour channels, never dimmer, strobe or movement.

    Lumora's own RGB profiles use inverted CMY attributes for additive emitters.
    Uninverted CMY (for example subtractive moving-head flags) is NOT RGB.
    """
    suffix = "" if cell is None else f".{cell}"
    rgb = [(role + suffix, role + "_led" + suffix) for role in ROLES[:3]]
    direct = [[name for name in pair if name in attributes] for pair in rgb]
    cmy = tuple(role + suffix for role in ("cyan", "magenta", "yellow"))
    complementary = all(name in attributes and name in inverted for name in cmy)
    if any(len(names) > 1 for names in direct) or (all(direct) and complementary):
        raise ValueError(f"ambiguous RGB{suffix}")
    if all(direct):
        result = [names[0] for names in direct]
        complement = False
    elif complementary and not any(direct):
        result = list(cmy)
        complement = True
    else:
        raise ValueError(f"no unambiguous additive RGB{suffix}")
    whites = [name for name in ("white" + suffix, "white_led" + suffix)
              if name in attributes]
    if len(whites) > 1:
        raise ValueError(f"ambiguous white{suffix}")
    result.append(whites[0] if whites else None)
    return tuple(result), complement


def additive(name, inverted):
    """The additive subset of the desk colour attributes; never UV or flags."""
    kind = re.sub(r"_[0-9]+$", "", name)
    direct = ("red", "green", "blue", "white", "warm_white", "cool_white",
              "amber", "lime", "light_blue", "cyan_led", "blue_green",
              "purple", "pink", "magenta_led", "yellow_led",
              "red_led", "green_led", "blue_led", "white_led")
    return (kind in direct or
            kind in ("cyan", "magenta", "yellow") and inverted or
            (kind.startswith(("colour_add_", "colour_rgb_"))
             and re.fullmatch(r"[a-z0-9_]+", kind) is not None))


def parse_spectra(raw):
    obj(raw, ("revision", "matrix", "reached"), ("revision", "matrix", "reached"))
    integer(raw["revision"], 1, 1)
    reached = array(raw["reached"], 3, 3)
    for value in reached:
        flag(value)
    matrix = raw["matrix"]
    if not isinstance(matrix, dict) or not 3 <= len(matrix) <= 16:
        raise ValueError("Spectra calibration needs 3–16 emitter rows")
    result = []
    for name, row in sorted(matrix.items()):
        if not isinstance(name, str) or not 1 <= len(name) <= 60 or "." in name or not additive(name, True):
            raise ValueError("Spectra calibration contains a non-additive attribute")
        coefficients = vector(row, 3)
        if sum(coefficients) > 1.000000001:
            raise ValueError("Spectra calibration row exceeds full output")
        result.append((name, coefficients))
    if any(not any(row[i] > 0 for _, row in result) for i in range(3)):
        raise ValueError("Spectra calibration has an empty primary")
    return tuple(result)


def calibrated_channels(matrix, attributes, inverted, cell, required):
    suffix = "" if cell is None else f".{cell}"
    available = {}
    for channel in attributes:
        if cell is None and "." in channel:
            continue
        if cell is not None and not channel.endswith(suffix):
            continue
        name = channel[:-len(suffix)] if suffix else channel
        if additive(name, channel in inverted):
            available[name] = channel
    if set(available) != {name for name, _ in matrix} or not set(required) - {None} <= set(available.values()):
        raise ValueError("Spectra calibration does not match all additive attributes for the target")
    return tuple(available[name] for name, _ in matrix)


def targets(items, rig, limit=MAX_PIXELS):
    result = []
    for item in array(items, 1, limit):
        obj(item, ("id", "first", "count", "length", "per_metre"), ("id",))
        if "length" in item or "per_metre" in item:
            if "count" in item:
                raise ValueError("Choose count or strip density")
            length = num(item.get("length"), .001, WORLD_LIMIT)
            density = num(item.get("per_metre"), .001, 100000)
            item = dict(item, first=item.get("first",1), count=math.floor(length*density+.5))
        unit = item["id"]
        if not isinstance(unit, str) or unit not in rig:
            raise ValueError("a mapped fixture ID is not in this rig")
        if "first" in item or "count" in item:
            first = integer(item.get("first"), 1, 1000000)
            count = integer(item.get("count"), 1, limit)
            result.extend((unit, i) for i in range(first, first + count))
        else:
            result.append((unit, None))
        if len(result) > limit:
            raise ValueError(f"at most {limit} pixels")
    return result


def parse_raster(raw_image, side=32):
    image = obj(raw_image, ("width", "height", "rgba"), ("width", "height", "rgba"))
    w, h = integer(image["width"], 1, side), integer(image["height"], 1, side)
    rgba = image["rgba"]
    if not isinstance(rgba, str) or len(rgba) > 4 * ((side * side * 4 + 2) // 3):
        raise ValueError("invalid bounded raster")
    try:
        raw = base64.b64decode(rgba, validate=True)
    except (ValueError, binascii.Error) as error:
        raise ValueError("invalid raster encoding") from error
    if len(raw) != w * h * 4:
        raise ValueError("raster byte count does not match dimensions")
    return w, h, raw


class FrameLease:
    """One explicit, session-bound source. Re-reading a frame is not a heartbeat."""
    def __init__(self, token, field="raster", parse=lambda raw: parse_raster(raw, STREAM_SIDE)):
        self.token_factory = token
        self.field, self.parse = field, parse
        self.reset()

    def reset(self):
        self.token = self.token_factory()
        self.publisher = None
        self.sequence = -1
        self.frame = None
        self.seen = None

    def step(self, raw, now):
        if self.publisher is not None and (raw is None or now - self.seen >= STREAM_LEASE):
            # A different publisher or a replay cannot revive a lost lease.
            self.reset()
            return True
        if not isinstance(raw, dict) or raw.get("token") != self.token:
            return False
        publisher = raw.get("publisher")
        if (not isinstance(publisher, str) or len(publisher) != 32
                or any(c not in "0123456789abcdef" for c in publisher)):
            return False
        if self.publisher is not None and publisher != self.publisher:
            return False
        seq = raw.get("seq")
        if type(seq) is not int or not self.sequence < seq <= 2**53 - 1:
            return False
        try:
            fields = ("token", "publisher", "seq", self.field)
            obj(raw, fields, fields)
            frame = self.parse(raw[self.field])
        except (ValueError, TypeError):
            if self.publisher is not None:
                self.reset()
                return True
            return False
        self.publisher, self.sequence, self.frame, self.seen = publisher, seq, frame, now
        return False

    def status(self, required):
        return {"required": required, "token": self.token if required else None,
                "ready": required and self.frame is not None,
                "publisher": self.publisher if required else None,
                "seq": self.sequence if required else -1}


def parse_places(raw, ids):
    """Complete, ordered world-space coordinates for the current plan only."""
    places = array(raw, len(ids), len(ids))
    result = {}
    for entry, unit in zip(places, ids):
        row = array(entry, 4, 4)
        if row[0] != unit:
            raise ValueError("unexpected placement target")
        result[unit] = vector(row[1:], 3, -WORLD_LIMIT, WORLD_LIMIT)
    return result


def node_layers(raw_layers):
    parsed = []
    for layer in array(raw_layers,1,MAX_LAYERS):
        if isinstance(layer,dict) and layer.get("kind")=="shader":
            obj(layer,("kind","expression","values","opacity","blend","mask"),("kind","expression"))
            text = gpu.shader.expression(layer["expression"])
            solid = {k:v for k,v in layer.items() if k not in ("expression","values")}
            solid.update(kind="solid",a=list(vector(layer.get("values",[0,0,0,0]),4)))
            parsed.append((solid,text))
        elif isinstance(layer,dict) and layer.get("kind")=="nodes":
            obj(layer,("kind","nodes","opacity","blend","mask"),("kind","nodes"))
            graph = nodes.Graph(layer["nodes"],parse_raster)
            solid = {k:v for k,v in layer.items() if k!="nodes"}
            solid.update(kind="solid",a=[0,0,0,0])
            parsed.append((solid,graph))
        else:
            parsed.append((layer,None))
    layers = parse_layers([v for v,_ in parsed])
    return tuple(replace(layer,kind="shader" if isinstance(graph,str) else "nodes",raster=graph) if graph else layer
                 for layer,(_,graph) in zip(layers,parsed))


def parse_layers(raw_layers):
    names = []
    layers = []
    if any(isinstance(v,dict) and v.get("kind") in ("nodes","shader")
           for v in array(raw_layers,1,MAX_LAYERS)):
        return node_layers(raw_layers)
    for layer in array(raw_layers, 1, MAX_LAYERS):
        obj(layer, ("kind", "a", "b", "axis", "scale", "speed", "width",
                    "opacity", "blend", "mask", "raster", "source", "picture"), ("kind",))
        kind = choice(layer["kind"], ("solid", "gradient", "checker", "band", "raster", "stream"))
        raster = None
        if kind == "raster":
            raster = parse_raster(layer.get("raster"))
        elif "raster" in layer:
            raise ValueError("raster data requires a raster layer")
        a = vector(layer.get("a", [0, 0, 0, 0]) if kind in ("raster", "stream") else layer.get("a"), 4)
        b = vector(layer.get("b", [0, 0, 0, 0]), 4)
        axis = ("x", "y", "z").index(choice(layer.get("axis", "x"), ("x", "y", "z")))
        scale = integer(layer.get("scale", 4), 1, 128)
        speed = num(layer.get("speed", .2), -8, 8)
        width = num(layer.get("width", .2), .001, 1)
        mask = None
        if "mask" in layer:
            area = obj(layer["mask"], ("min", "max", "travel", "period"), ("min", "max"))
            lo, hi = vector(area["min"], 3), vector(area["max"], 3)
            if any(a > b for a, b in zip(lo, hi)):
                raise ValueError("mask min exceeds max")
            travel = vector(area.get("travel", [0, 0, 0]), 3, -1, 1)
            period = num(area.get("period", 1), .1, 3600)
            mask = (lo, hi, travel, period)
        name = layer.get("source", "")
        if "source" in layer:
            if kind != "stream" or not isinstance(name, str) or not re.fullmatch(r"[A-Za-z0-9_-]{1,24}", name):
                raise ValueError("Choose a short stream source name")
            if name not in names:
                names.append(name)
            if len(names) > 4:
                raise ValueError("At most four named sources")
        transform = ()
        if "picture" in layer:
            if kind not in ("stream", "raster"):
                raise ValueError("Picture transform needs a picture")
            spec = obj(layer["picture"], ("crop", "zoom", "turn", "move"), ())
            x, y, w, h = vector(spec.get("crop", [0,0,1,1]), 4)
            if not w or not h or x+w > 1 or y+h > 1:
                raise ValueError("Crop outside picture")
            angle = math.radians(num(spec.get("turn", 0), -360, 360))
            transform = (x,y,w,h, math.cos(angle),math.sin(angle),
                         vector(spec.get("zoom", [1,1]), 2, .001, 100),
                         vector(spec.get("move", [0,0]), 2, -10, 10))
        layers.append(Layer(kind, a, b, axis, scale, speed, width,
                            num(layer.get("opacity", 1), 0, 1),
                            choice(layer.get("blend", "over"), ("over", "add", "multiply", "max")), mask, raster,
                            name, names.index(name) if name else -1, transform))
    return tuple(layers)


def anchor(name, ids):
    if not isinstance(name,str) or not name or len(name.encode()) > 64:
        raise ValueError("Invalid tracking target")
    ids.add(name)
    if len(ids) > MAX_FOLLOW:
        raise ValueError("Too many targets")
    return name


def zone_weight(zone, point, places):
    if not zone:
        return 1.
    target, shape, size, edge = zone
    center = (places or {}).get(target)
    if center is None:
        return 0.
    delta = [abs(a-b) for a,b in zip(point,center)]
    distance = (size[0]-math.hypot(*delta) if shape=="ball"
                else min(r-d for r,d in zip(size,delta)))
    return clamp(distance/edge) if edge else float(distance>=0)


MAX_MAPPING_FILE = 512 * 1024


def media_file(digest):
    # The folder comes only from the operator, never from an untrusted show.
    folder = Path(os.environ.get("LUMORA_PIXEL_MEDIA", ""))
    if not folder.is_absolute() or not folder.is_dir():
        raise ValueError("Set LUMORA_PIXEL_MEDIA to the absolute show media folder")
    if not isinstance(digest, str) or not re.fullmatch("[0-9a-f]{64}", digest):
        raise ValueError("Invalid pixel mapping reference")
    path = folder / f"pixelmap-{digest}.json"
    if path.is_symlink():
        raise ValueError("Pixel mapping cannot be a symbolic link")
    return path


def read_mapping(path):
    if not path.is_file():
        raise ValueError("Missing mapping in the show media folder")
    with path.open("rb") as source:
        data = source.read(MAX_MAPPING_FILE + 1)
    if len(data) > MAX_MAPPING_FILE:
        raise ValueError("Pixel mapping exceeds 512 KiB")
    return data


def decode_mapping(data):
    mapping = json.loads(data.decode("utf8"))
    obj(mapping, ("strips", "layers", "types", "tracking", "tracking_transform",
                  "renderer", "stream_input", "loss"), ("strips", "layers"))
    json.dumps(mapping, allow_nan=False).encode("utf8")
    return mapping


def store_mapping(source):
    if not source.is_file():
        raise ValueError(f"No mapping file at {source}")
    data = read_mapping(source)
    decode_mapping(data)
    digest = hashlib.sha256(data).hexdigest()
    destination = media_file(digest)
    try:
        with destination.open("xb") as target:
            target.write(data)
    except FileExistsError:
        if read_mapping(destination) != data:
            raise ValueError("Existing mapping is damaged")
    return {"pixel_file": digest}


def resolve_mapping(settings):
    # Only this function marks a mapping as read from a file: a setting of the
    # same name must not lift the byte limit of an inline mapping.
    settings = {key: value for key, value in settings.items() if key != "_file_source"}
    ref = settings.get("mapping")
    if not isinstance(ref, dict) or set(ref) != {"pixel_file"}:
        return settings
    try:
        digest = ref["pixel_file"]
        data = read_mapping(media_file(digest))
        if hashlib.sha256(data).hexdigest() != digest:
            raise ValueError("Pixel mapping file changed")
        return dict(settings, mapping=decode_mapping(data), _file_source=digest)
    except (OSError, ValueError, RecursionError):
        return dict(settings, mapping=None, _file_source="missing")


def make_plan(mapping, raw_rig, *, external=False):
    obj(mapping, ("strips", "layers", "types", "tracking", "tracking_transform", "renderer", "stream_input", "loss"), ("strips", "layers"))
    renderer = choice(mapping.get("renderer", "cpu"), ("cpu", "gpu", "distributed"))
    return motion_plan(mapping, raw_rig, renderer, external)


def motion_plan(mapping, raw_rig, renderer, external):
    layers = array(mapping.get("layers"),1,MAX_LAYERS)
    follow_ids = set()
    motion = mapping.get("tracking_transform",{})
    if not isinstance(motion,dict):
        raise ValueError("Invalid tracking transform")
    space = obj(motion.get("room",{}),("origin","span"))
    room = (vector(space.get("origin",[0,0,0]),3,-WORLD_LIMIT,WORLD_LIMIT),
            num(space.get("span",1),.001,WORLD_LIMIT))
    zones = [None]*len(layers)
    for spec in array(motion.get("zones",[]),0,len(layers)):
        obj(spec,("layer","target","shape","size","edge"),("layer","target","shape","size"))
        index = integer(spec["layer"],1,len(layers))-1
        if zones[index]:
            raise ValueError("One zone per layer")
        shape = choice(spec["shape"],("ball","box"))
        size = vector(spec["size"],1 if shape=="ball" else 3,.000001,WORLD_LIMIT)
        zones[index] = (anchor(spec["target"],follow_ids),shape,size,
                        num(spec.get("edge",0),0,WORLD_LIMIT))
    if any(zones) and mapping.get("renderer","cpu")!="cpu":
        raise ValueError("Select CPU for moving zones")
    loss = choice(motion.get("on_loss","release"),("hold","fade","release"))
    fade = num(motion.get("fade_seconds",1),.01,3600)
    plan = base_plan(mapping, raw_rig, follow_ids, renderer, external)
    return replace(plan,zones=tuple(zones),on_loss=loss,fade_seconds=fade,room=room)


def base_plan(mapping, raw_rig, follow_ids, renderer, external):
    pixel_limit = MAX_DISTRIBUTED_PIXELS if renderer == "distributed" else MAX_PIXELS
    key_limit = MAX_DISTRIBUTED_KEYS if renderer == "distributed" else MAX_KEYS
    rig = {u["id"]: u for u in raw_rig}
    types = mapping.get("types", {})
    if not isinstance(types, dict) or len(types) > 32:
        raise ValueError("at most 32 named fixture-type settings")
    kinds = {}
    for name, config in types.items():
        if not isinstance(name, str) or not 1 <= len(name) <= 64:
            raise ValueError("invalid fixture-type name")
        obj(config, ("gamma", "max_sum", "spectra"))
        kinds[name] = (num(config.get("gamma", 1), .1, 5),
                       num(config.get("max_sum", 4), 0, 4),
                       parse_spectra(config["spectra"]) if "spectra" in config else None)
    pixels, used = [], set()
    for strip in array(mapping["strips"], 1, MAX_STRIPS):
        obj(strip, ("targets", "origin", "end", "columns", "serpentine",
                    "reverse", "rotate", "mirror_x", "mirror_y", "points", "follow", "centres", "scenery"), ("targets",))
        ordered = targets(strip["targets"], rig, pixel_limit)
        explicit, follow = None, None
        if "scenery" in strip:
            if set(strip) != {"targets","scenery"}:
                raise ValueError("Scenery uses local offsets")
            move = obj(strip["scenery"],("target","heading","offsets"),("target","heading","offsets"))
            follow = (anchor(move["target"],follow_ids),anchor(move["heading"],follow_ids),"scenery")
            explicit = tuple(vector(v,3,-WORLD_LIMIT,WORLD_LIMIT)
                             for v in array(move["offsets"],len(ordered),len(ordered)))
        if "follow" in strip:
            if set(strip) != {"targets", "follow"} or any(cell is not None for _, cell in ordered):
                raise ValueError("follow uses whole fixtures and fixed world bounds only")
            frame = obj(strip["follow"], ("center", "span"), ("center", "span"))
            follow = (vector(frame["center"], 3, -WORLD_LIMIT, WORLD_LIMIT),
                      num(frame["span"], .001, WORLD_LIMIT))
            follow_ids.update(unit for unit, _ in ordered)
            if len(follow_ids) > MAX_FOLLOW or any(len(json.dumps(unit, ensure_ascii=False).encode()) > 66 for unit in follow_ids):
                raise ValueError("follow supports at most 24 placed fixtures with bounded IDs")
        if "centres" in strip:
            if set(strip) != {"targets","centres"} or any(cell is None for _,cell in ordered):
                raise ValueError("Real positions require numbered cells only")
            world = [vector(v,3,-WORLD_LIMIT,WORLD_LIMIT)
                     for v in array(strip["centres"],len(ordered),len(ordered))]
            bounds = [(min(axis),max(axis)) for axis in zip(*world)]
            span = max(.001,max(b-a for a,b in bounds))
            explicit = tuple(tuple(clamp(.5+(x-(a+b)/2)/span) for x,(a,b) in zip(v,bounds))
                             for v in world)
        if "points" in strip:
            if set(strip) - {"targets", "points"}:
                raise ValueError("explicit points cannot be combined with grid transforms")
            explicit = tuple(vector(point, 3) for point in array(strip["points"], len(ordered), len(ordered)))
        if flag(strip.get("reverse", False)):
            ordered.reverse()
        columns = integer(strip.get("columns", len(ordered)), 1, len(ordered))
        rows = (len(ordered) + columns - 1) // columns
        origin = vector(strip.get("origin", [0, 0, 0]), 3)
        end = vector(strip.get("end", [1, 1 if rows > 1 else 0, 0]), 3)
        serpentine = flag(strip.get("serpentine", False))
        mx, my = flag(strip.get("mirror_x", False)), flag(strip.get("mirror_y", False))
        rotate = choice(integer(strip.get("rotate", 0), 0, 270), (0, 90, 180, 270))
        for index, (unit, cell) in enumerate(ordered):
            if (unit, cell) in used:
                raise ValueError("a fixture/cell is mapped more than once")
            used.add((unit, cell))
            row, col = divmod(index, columns)
            if serpentine and row % 2:
                col = columns - 1 - col
            x = col / (columns - 1) if columns > 1 else 0
            y = row / (rows - 1) if rows > 1 else 0
            z = index / (len(ordered) - 1) if len(ordered) > 1 else 0
            if mx:
                x = 1 - x
            if my:
                y = 1 - y
            x, y = {0: (x, y), 90: (1 - y, x), 180: (1 - x, 1 - y),
                    270: (y, 1 - x)}[rotate]
            xyz = explicit[index] if explicit is not None else tuple(a + (b - a) * t for a, b, t in zip(origin, end, (x, y, z)))
            if follow is not None and len(follow)==2:
                xyz = (.5, .5, .5)
            info = rig[unit]
            attributes = frozenset(info["attributes"])
            inverted = frozenset(info.get("inverted", []))
            channels, complement = channels_for(attributes, inverted, cell)
            gamma, cap, matrix = kinds.get(info.get("kind"), (1., 4., None))
            if matrix is not None:
                channels = calibrated_channels(matrix, attributes, inverted, cell, channels)
            pixels.append(Pixel(unit, cell, xyz, channels, complement, gamma, cap, follow,
                                matrix, inverted))
            if len(pixels) > pixel_limit:
                raise ValueError(f"at most {pixel_limit} pixels")
    layers = parse_layers(mapping["layers"])
    if renderer!="gpu" and any(l.kind=="shader" for l in layers):
        raise ValueError("Shader layers require GPU rendering")
    if renderer=="gpu" and any(l.kind=="nodes" for l in layers):
        raise ValueError("Node layers require CPU or CPU workers")
    if follow_ids or any(layer.kind == "stream" for layer in layers) or renderer == "distributed":
        limit = FOLLOW_MAPPING_BYTES if follow_ids else STREAM_MAPPING_BYTES if any(layer.kind == "stream" for layer in layers) else 7600
        if renderer == "distributed":
            limit = max(1000, limit-DISTRIBUTED_SETTINGS_RESERVE)
        if not external and len(json.dumps(mapping, separators=(",", ":"), ensure_ascii=False).encode()) > limit:
            raise ValueError(f"live/distributed mapping must fit within {limit} bytes")
    # Explicit bound also for a single transaction with both values and gone.
    if sum(c is not None for p in pixels for c in p.channels) > key_limit:
        raise ValueError("too many destination attributes")
    bindings = mapping.get("tracking", {})
    if not isinstance(bindings, dict) or set(bindings) - follow_ids:
        raise ValueError("tracking bindings must name followed fixture IDs")
    if any(not isinstance(marker, str) or not re.fullmatch(r"[A-Za-z0-9_.:-]{1,48}", marker) for marker in bindings.values()):
        raise ValueError("tracking markers must be 1–48 safe ID characters")
    if len(set(bindings.values())) != len(bindings):
        raise ValueError("each external tracking marker must be unique")
    transform = obj(mapping.get("tracking_transform", {}), ("axes", "offset", "zones", "room", "on_loss", "fade_seconds"))
    axes = tuple(integer(axis, -3, 3) for axis in array(transform.get("axes", [1,2,3]), 3, 3))
    if {abs(axis) for axis in axes} != {1,2,3}:
        raise ValueError("tracking axes must be a signed permutation of 1, 2, 3")
    offset = vector(transform.get("offset", [0,0,0]), 3, -WORLD_LIMIT, WORLD_LIMIT)
    stream_input = choice(mapping.get("stream_input", "browser"), ("browser", "tcp", "file", "multiple"))
    if stream_input == "tcp" and not any(layer.kind == "stream" for layer in layers):
        raise ValueError("Native TCP input requires a stream layer")
    streams = [l for l in layers if l.kind == "stream"]
    if stream_input == "multiple" and (not streams or any(not l.source for l in streams)):
        raise ValueError("Give each stream layer a source name")
    if stream_input != "multiple" and any(l.source for l in streams):
        raise ValueError("Select multiple sources for named layers")
    return Plan(tuple(pixels), tuple(layers), tuple(sorted(follow_ids)), tuple(sorted(bindings.items())),
                axes, offset, renderer, stream_input, choice(mapping.get("loss","all"), ("all","layer")))


def raster_index(xyz, w, h):
    # The first row is the top, while stage Y increases upwards. Keep the
    # exact double-precision nearest-neighbour decision for either renderer.
    col = min(w - 1, math.floor(xyz[0] * w))
    row = min(h - 1, math.floor((1 - xyz[1]) * h))
    return row * w + col


def atlas(frames):
    """A four-texel directory followed by packed RGBA planes, within worker limits."""
    raw = bytearray(16)
    for slot, frame in enumerate(frames):
        if frame is None:
            continue
        w, h, data = frame
        if slot >= 4 or not (1 <= w <= 127 and 1 <= h <= 127) or len(data) != w*h*4:
            raise ValueError("Invalid source plane")
        raw[4*slot:4*slot+4] = bytes((w,h)) + (len(raw)//4).to_bytes(2,"little")
        raw.extend(data)
    raw.extend(bytes(-len(raw) % 1024))
    return 256, len(raw)//1024, bytes(raw)


def texel(layer, xyz, raster):
    if raster is None:
        return 0xffffffff
    w, h, raw = raster
    start = 0
    if layer.slot >= 0:
        i = layer.slot*4
        if len(raw) < 16:
            return 0xffffffff
        w, h = raw[i:i+2]
        start = int.from_bytes(raw[i+2:i+4],"little")
        if not w or not h or start < 4 or (start+w*h)*4 > len(raw):
            return 0xffffffff
    if layer.transform:
        x,y,cw,ch,c,s,(zx,zy),(dx,dy) = layer.transform
        a,b = xyz[0]-.5-dx, xyz[1]-.5-dy
        u,v = (a*c+b*s)/zx+.5, (b*c-a*s)/zy+.5
        if not (0 <= u <= 1 and 0 <= v <= 1):
            return 0xffffffff
        col = min(math.ceil((x+cw)*w)-1, math.floor((x+u*cw)*w))
        row = min(math.ceil((y+ch)*h)-1, math.floor((y+(1-v)*ch)*h))
        return start + row*w + col
    return start + raster_index(xyz,w,h)


def media_rows(layers, positions, linear, source):
    pictures = [(l, source if l.kind == "stream" else l.raster)
                for l in layers if l.kind in ("raster", "stream")]
    if not pictures:
        return None
    return [(flag, tuple(texel(l,xyz,r) if inside else 0xffffffff for l,r in pictures))
            for flag,(xyz,inside) in zip(linear,positions)]


def gpu_media_rows(plan, positions, source):
    return media_rows(plan.layers, positions, [p.spectra is not None for p in plan.pixels], source)


def sample(layer, xyz, seconds, source=None, linear=False):
    if layer.kind in ("raster", "stream"):
        raster = source if layer.kind == "stream" else layer.raster
        if raster is None:
            return (0., 0., 0., 0.), 0.
        w, h, raw = raster
        index = texel(layer, xyz, raster)
        if index == 0xffffffff:
            return (0., 0., 0., 0.), 0.
        at = index * 4
        r, g, b, alpha = raw[at:at + 4]
        rgb = tuple(v / 255 for v in (r, g, b))
        if linear:
            rgb = tuple(v / 12.92 if v <= .04045 else ((v + .055) / 1.055) ** 2.4 for v in rgb)
        return (*rgb, 0.), alpha / 255
    if layer.kind=="nodes":
        return layer.raster.evaluate(xyz,seconds,linear),1.
    if layer.kind == "solid":
        return layer.a, 1.
    mix = sample_mix(layer, xyz, seconds)
    return tuple(a + (b - a) * mix for a, b in zip(layer.a, layer.b)), 1.


def sample_mix(layer, xyz, seconds):
    if layer.kind == "gradient":
        return xyz[layer.axis]
    if layer.kind == "checker":
        return sum(math.floor(v * layer.scale) for v in xyz) % 2
    phase = (xyz[layer.axis] - seconds * layer.speed) % 1
    return 0 if phase < layer.width else 1


def visible(layer, xyz, seconds):
    if layer.mask is None:
        return True
    lo, hi, travel, period = layer.mask
    phase = (seconds % period) / period
    move = 1 - abs(2 * phase - 1)
    return all(a <= x - d * move <= b for x, a, b, d in zip(xyz, lo, hi, travel))


def position(pixel, places, room=((0.,0.,0.),1.)):
    if pixel.follow is None:
        return pixel.xyz, True
    if len(pixel.follow)==3:
        origin, heading, _ = pixel.follow
        start, end = ((places or {}).get(name) for name in (origin,heading))
        if not start or not end or start[:2]==end[:2]:
            return (0.,0.,0.),False
        angle = math.atan2(end[1]-start[1],end[0]-start[0])
        x,y,z = pixel.xyz
        c,s = math.cos(angle),math.sin(angle)
        point = (start[0]+x*c-y*s,start[1]+x*s+y*c,start[2]+z)
        point = tuple((v-o)/room[1] for v,o in zip(point,room[0]))
        return tuple(map(clamp,point)),all(-1e-9<=v<=1+1e-9 for v in point)
    center, span = pixel.follow
    point = (places or {}).get(pixel.unit)
    if point is None:
        return pixel.xyz, False
    world = tuple(.5 + (v - c) / span for v, c in zip(point, center))
    return tuple(clamp(v) for v in world), all(-1e-9 <= v <= 1 + 1e-9 for v in world)


def procedural_rows(layers, positions, seconds):
    # Decide discontinuous cases in double precision exactly as CPU rendering
    # does. GPU performs continuous gradient sampling and all layer blending.
    rows = []
    maskless = all(layer.mask is None for layer in layers)
    binary = [(1 << i, layer) for i, layer in enumerate(layers)
              if layer.kind in ("checker", "band")]
    all_enabled = (1 << len(layers)) - 1
    for xyz, inside in positions:
        enabled = (all_enabled if maskless else sum(1 << i for i, layer in enumerate(layers)
                                                    if visible(layer, xyz, seconds))) if inside else 0
        choices = sum(bit for bit, layer in binary if enabled & bit and sample_mix(layer, xyz, seconds))
        rows.append((xyz, enabled, choices))
    return rows


def compose_cpu(layers, linear, xyz, inside, seconds, source, zones=(), places=None, room=None):
    result = (0., 0., 0., 0.)
    for i,layer in enumerate(layers if inside else ()):
        if not visible(layer, xyz, seconds):
            continue
        src, alpha = sample(layer, xyz, seconds, source, linear)
        if zones:
            world = tuple(o+x*room[1] for o,x in zip(room[0],xyz))
            alpha *= zone_weight(zones[i],world,places)
        blend = {
            "over": lambda d, s: s, "add": lambda d, s: clamp(d + s),
            "multiply": lambda d, s: d * s, "max": max,
        }[layer.blend]
        result = tuple(clamp(d + (blend(d, s) - d) * layer.opacity * alpha)
                       for d, s in zip(result, src))
    return result


def gpu_rows(plan, positions, seconds):
    return procedural_rows(plan.layers, positions, seconds)


def compose_linear(layers, positions, linear, seconds, source, compositor=None):
    """RGBW composition without fixture identities or final output encoding."""
    if len(positions) != len(linear):
        raise ValueError("pixel position/colour-space count mismatch")
    if compositor is not None:
        rows = procedural_rows(layers, positions, seconds)
        media = media_rows(layers, positions, linear, source)
        result = compositor.compose(rows, media, source) if media is not None else compositor.compose(rows)
    elif all(layer.kind == "solid" and layer.mask is None for layer in layers):
        # A maskless solid stack is spatially and colour-space independent.
        # This preserves exact CPU arithmetic and avoids identical per-pixel work.
        colour = compose_cpu(layers,False,(0.,0.,0.),True,seconds,None)
        result = [colour if inside else (0.,0.,0.,0.) for _,inside in positions]
    else:
        result = [compose_cpu(layers, flag, xyz, inside, seconds, source)
                  for flag, (xyz, inside) in zip(linear, positions)]
    return distributed.valid_colours(result,len(positions))


def finish_pixel(pixel, xyz, result):
    """Pure final conversion to fixture values and preview."""
    # Calibrated types use a linear RGB basis exported from Spectra data.
    # The white plane is achromatic input, not a bypass of calibration.
    if pixel.spectra is not None:
        rgb = tuple(clamp(v + result[3]) for v in result[:3])
        result = tuple(clamp(sum(v * c for v, c in zip(rgb, row)))
                       for _, row in pixel.spectra)
    # RGB-only devices get the explicit white component through RGB.
    elif pixel.channels[3] is None:
        result = tuple(clamp(v + result[3]) for v in result[:3]) + (0.,)
    corrected = tuple(v ** pixel.gamma for v in result)
    total = sum(corrected)
    scale = min(1., pixel.max_sum / total) if total else 1.
    levels = tuple(math.floor(clamp(v * scale) * 65535 + .5) for v in corrected)
    rows = []
    for index, (channel, level) in enumerate(zip(pixel.channels, levels)):
        if channel is not None:
            turned = (channel in pixel.inverted if pixel.spectra is not None
                      else pixel.complement and index < 3)
            rows.append(((pixel.unit, channel), 65535 - level if turned else level))
    if pixel.spectra is not None:
        colour = tuple(math.floor(clamp(v ** pixel.gamma * scale) * 255) for v in rgb)
    else:
        r, g, b, w = levels
        colour = tuple(min(65535, v + w) // 257 for v in (r, g, b))
    return tuple(rows), (*(round(x, 6) for x in xyz), *colour)


def render(plan, seconds, source=None, places=None, compositor=None, coordinator=None, cache=None):
    """A 16-bit fixture-attribute frame and a bounded preview, for one explicit time."""
    seconds = num(seconds, -1e12, 1e12)
    values, preview = {}, []
    origin,span = plan.room
    def locate(pixel):
        if pixel.follow and len(pixel.follow)==3:
            return position(pixel, places, plan.room)
        return position(pixel,places)
    positions = [locate(pixel) for pixel in plan.pixels]
    linear = [pixel.spectra is not None for pixel in plan.pixels]
    if any(plan.zones):
        composed = [compose_cpu(plan.layers,flag,xyz,inside,seconds,source,plan.zones,places,plan.room)
                    for flag,(xyz,inside) in zip(linear,positions)]
    elif coordinator is not None:
        composed = distributed.valid_colours(coordinator.compose(positions,linear,seconds,source),len(positions))
    else:
        if compositor is not None and any(pixel.gamma < 1 for pixel in plan.pixels):
            raise ValueError("GPU compositor requires gamma >= 1")
        composed = compose_linear(plan.layers, positions, linear, seconds, source, compositor)
    if cache is not None and coordinator is not None:
        return cache.finish(plan, positions, composed)
    for pixel, (xyz, _), result in zip(plan.pixels, positions, composed):
        rows, colour = finish_pixel(pixel, xyz, result)
        values.update(rows)
        preview.append(list(colour))
    return values, preview


class RenderDeltaCache:
    """Reuse only final per-pixel conversion after a complete validated frame.

    Never skip a worker request or liveness/colour validation. Retain at most
    one frame, invalidated on plan identity or coordinator teardown.
    """
    def __init__(self):
        self.clear()

    def clear(self):
        self.plan = None
        self.entries = ()
        self.sample = ()

    def finish(self, plan, positions, composed):
        old = self.entries if self.plan is plan else ()
        n = len(positions)
        # Sample only to decide whether caching is worthwhile. It never
        # decides whether a pixel changed or whether a frame is valid.
        indices = range(min(64, n))
        sample = tuple((positions[i][0], tuple(composed[i])) for i in indices)
        dense = (self.plan is plan and self.sample and
                 sum(a != b for a, b in zip(self.sample, sample)) > len(sample) // 2)
        if dense:
            values, preview = {}, []
            for pixel, (xyz, _), result in zip(plan.pixels, positions, composed):
                rows, colour = finish_pixel(pixel, xyz, result)
                values.update(rows)
                preview.append(list(colour))
            self.plan, self.entries, self.sample = plan, (), sample
            return values, preview
        entries, values, preview = [], {}, []
        for i, (pixel, (xyz, _), result) in enumerate(zip(plan.pixels, positions, composed)):
            # Snapshot mutable worker results; position and Plan are immutable.
            inputs = (xyz, tuple(result))
            if i < len(old) and old[i][0] == inputs:
                entry = old[i]
            else:
                entry = (inputs, finish_pixel(pixel, xyz, inputs[1]))
            entries.append(entry)
            rows, colour = entry[1]
            values.update(rows)
            preview.append(list(colour))
        self.plan, self.entries, self.sample = plan, tuple(entries), sample
        return values, preview


def rig_summary(rig):
    """Only bounded, RGB-capable fixture identities, not arbitrary output keys."""
    result = []
    for unit in rig:
        attrs = frozenset(unit["attributes"])
        inverted = frozenset(unit.get("inverted", []))
        cells = []
        for attr in attrs:
            base, dot, cell = attr.rpartition(".")
            if dot and base in ("red", "red_led", "cyan") and cell.isdecimal():
                try:
                    channels_for(attrs, inverted, int(cell))
                    cells.append(int(cell))
                except ValueError:
                    pass
        try:
            channels_for(attrs, inverted, None)
            whole = True
        except ValueError:
            whole = False
        if whole or cells:
            result.append({"id": unit["id"], "number": unit["number"], "whole": whole, "kind": unit.get("kind", ""),
                           "cells": sorted(set(cells))[:MAX_DISTRIBUTED_PIXELS]})
        if len(result) >= 96:
            break
    # Show's 64 KiB limit includes preview and metadata; trim the catalogue.
    while len(json.dumps(result).encode()) > 22000:
        result.pop()
    return result


def packet(new, previous):
    # Most static or slowly changing mappings have no change, or a small
    # delta. Do not sort the complete output map just to discard unchanged keys.
    if new == previous:
        return {"Set": {"values": [], "gone": []}}
    changed = ((key, value) for key, value in new.items() if previous.get(key) != value)
    rows = [[*key, value] for key, value in sorted(changed)]
    gone = [list(key) for key in sorted(previous.keys() - new.keys())]
    message = {"Set": {"values": rows, "gone": gone}}
    if (len(rows)+len(gone)>MAX_BATCH_ROWS
            or len(json.dumps(message, separators=(",", ":")).encode())>MAX_LOGICAL_BYTES):
        raise ValueError("mapping exceeds a bounded atomic Set batch")
    return message


def encode_record(record):
    return (json.dumps(record, separators=(",", ":")) + "\n").encode()


def prepare_batch(message, job):
    """Split one logical Set into bounded, ordered connection-local records.
    Preflight every record before sending a Begin; no subset is ever committed.
    Encode candidate chunks together instead of encoding each individual row.
    If a candidate will not fit, halve it until the exact encoded size fits.
    """
    values,gone=message["Set"]["values"],message["Set"]["gone"]
    if not 0<len(values)+len(gone)<=MAX_BATCH_ROWS:
        raise ValueError("invalid Set batch row count")
    begin={"SetBatch":{"Begin":{"id":job,"values":len(values),"gone":len(gone)}}}
    commit={"SetBatch":{"Commit":{"id":job}}}
    first,last=encode_record(begin),encode_record(commit)
    records=[(begin,first)]
    begin_size,commit_size=len(first),len(last)
    if max(begin_size,commit_size)>=MAX_PACKET:
        raise ValueError("Set batch exceeds wire budget")
    total=begin_size+commit_size
    for name,rows in (("values",values),("gone",gone)):
        start=0
        while start<len(rows):
            count=min(BATCH_CHUNK_ROWS,len(rows)-start)
            while True:
                chunk={"values":[],"gone":[]}
                chunk[name]=rows[start:start+count]
                record={"SetBatch":{"Chunk":{"id":job,"sequence":len(records)-1,**chunk}}}
                line=encode_record(record)
                if len(line)<MAX_PACKET:
                    break
                if count==1:
                    raise ValueError("Set batch row exceeds line budget")
                count//=2
            total+=len(line)
            if total>MAX_BATCH_BYTES:
                raise ValueError("Set batch exceeds wire budget")
            records.append((record,line))
            start+=count
    records.append((commit,last))
    return records


def batch_records(message, job):
    """Decoded records for inspection and tests; live sends reuse encoded lines."""
    return [record for record,_ in prepare_batch(message,job)]


class TrackingReceiver:
    """Explicit loopback-only UDP receiver; no discovery, DMX or network bind."""
    MAX_DATAGRAM = 4096
    MAX_BATCH = 32

    def __init__(self):
        self.socket = None
        self.address = None
        self.psn = None

    def configure(self, port, token):
        address = (port, token) if port is not None else None
        if address == self.address:
            return
        self.close()
        if address is None:
            return
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        try:
            sock.setblocking(False)
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 8192)
            sock.bind(("127.0.0.1", port))
        except OSError:
            sock.close()
            raise
        self.socket, self.address = sock, address

    def configure_psn(self, spec, token, ids):
        address = (spec, token, tuple(ids))
        if address == self.address:
            return
        self.close()
        factory = osc_tracking.Receiver if isinstance(spec,osc_tracking.Config) else psn.PSNReceiver
        if isinstance(spec,natnet.Config):
            factory = natnet.Receiver
        self.psn = factory(spec, token, ids)
        self.address = address

    def poll(self):
        if self.psn is not None:
            return self.psn.poll()
        if self.socket is None:
            return []
        rows = []
        # Bound work per tick. An overflowing receive queue is a loss of
        # tracking, not a way to stretch a cached position's lease.
        for _ in range(self.MAX_BATCH):
            try:
                raw, _ = self.socket.recvfrom(self.MAX_DATAGRAM + 1)
            except BlockingIOError:
                return rows
            if len(raw) > self.MAX_DATAGRAM:
                continue
            try:
                value = json.loads(raw)
            except (ValueError, UnicodeError, RecursionError):
                continue
            if isinstance(value, dict):
                rows.append(value)
        raise ValueError("tracking input overloaded")

    def close(self):
        if self.socket is not None:
            self.socket.close()
        if self.psn is not None:
            self.psn.close()
        self.socket, self.address, self.psn = None, None, None


def tracking_port(raw, token):
    if not isinstance(raw, dict) or set(raw) != {"token", "port"} or raw.get("token") != token:
        return None
    port = raw.get("port")
    return port if type(port) is int and 1024 <= port <= 65535 else None


def tracking_request(raw, token):
    if not isinstance(raw, dict) or raw.get("token") != token:
        return None
    if raw.get("protocol") == "natnet":
        return natnet.request(raw)
    if raw.get("protocol") == "osc":
        return osc_tracking.request(raw)
    if raw.get("protocol") == "psn":
        return psn.request(raw)
    port = tracking_port(raw, token)
    if port is None:
        raise ValueError("invalid loopback tracking request")
    return port



class Session:
    def __init__(self, token=lambda: secrets.token_hex(16), receiver=None, gpu_factory=gpu.Worker, media_receiver=None, distributed_factory=distributed.Coordinator):
        self.token = token
        self.signature = None
        self.arm = None
        self.plan = None
        self.error = None
        self.indexed = False
        self.held = {}
        self.was_armed = False
        self.catalogue = []
        self.source = FrameLease(token)
        self.shared = None
        self.shared_id = None
        self.ndi = self.ndi_id = None
        self.cameras = None
        self.scan_id = None
        self.movies = {}
        self.failed_movies = {}
        self.movie = None
        self.movie_id = None
        self.media_receiver = media_receiver
        self.media_port = None
        self.media_error = None
        self.geometry = FrameLease(token, "places", lambda raw: parse_places(raw, self.plan.desk_ids))
        self.tracking = FrameLease(token, "places", self.tracked_places)
        self.receiver = receiver
        self.lost = None
        self.tracking_port = None
        self.tracking_request = None
        self.tracking_error = None
        self.shader_token = None
        self.shader_allowed = False
        self.gpu_factory = gpu_factory
        self.gpu_worker = None
        self.use_gpu = False
        self.pending_gpu = False
        self.renderer_reason = None
        self.distributed_factory = distributed_factory
        self.coordinator = None
        self.render_cache = RenderDeltaCache()
        self.distributed_token = None
        self.distributed_request = None
        self.distributed_error = None
        self.distributed_ready = False

    def close(self):
        self.stop_distribution()
        self.stop_media()
        if self.gpu_worker is not None:
            self.gpu_worker.close()

    def select_renderer(self):
        self.use_gpu = False
        self.pending_gpu = False
        self.renderer_reason = None
        if self.plan.renderer != "gpu":
            return
        if self.shader_token and not self.shader_allowed:
            self.renderer_reason = "Shader blocked until explicitly allowed"
            return
        if any(pixel.gamma < 1 for pixel in self.plan.pixels):
            self.renderer_reason = "Shader requires gamma >= 1" if self.shader_token else "GPU requires gamma >= 1; CPU selected"
            return
        if self.held:
            # Do not initialize a device while a previous mapping owns output.
            self.pending_gpu = True
            self.renderer_reason = "GPU setup pending release"
            return
        try:
            if self.gpu_worker is None:
                self.gpu_worker = gpu.shader.Worker() if self.shader_token else self.gpu_factory()
            self.gpu_worker.configure(self.plan.layers, len(self.plan.pixels))
            self.use_gpu = True
        except Exception:
            if self.shader_token:
                self.block_shader()
            else:
                self.renderer_reason = "GPU unavailable; CPU selected (reapply to retry or restart plugin)"

    def block_shader(self):
        if self.gpu_worker:
            self.gpu_worker.close()
        self.gpu_worker = None
        self.use_gpu = self.shader_allowed = False
        self.arm,self.shader_token = self.token(),self.token()
        self.renderer_reason = "Shader failed or timed out. Output released"

    def stop_distribution(self, rotate=False):
        self.render_cache.clear()
        if self.coordinator is not None:
            self.coordinator.close()
        self.coordinator = None
        self.distributed_request = None
        self.distributed_ready = False
        self.distributed_token = self.token() if rotate else None

    def update_distribution(self, settings, mapping):
        if not self.plan or self.plan.renderer != "distributed":
            return
        try:
            requested = distributed.request(settings.get("_session_workers"),self.distributed_token,len(self.plan.pixels))
            if self.distributed_request is not None and requested != self.distributed_request:
                self.stop_distribution(rotate=True)
                self.arm = self.token()
                return
            if requested is None or self.coordinator is not None or self.held:
                return
            # Never run connection setup while a previous mapping owns keys.
            self.arm = self.token()
            self.distributed_request = requested
            self.coordinator = self.distributed_factory()
            self.coordinator.configure(requested,mapping["layers"],len(self.plan.pixels),
                                       allow_gpu=all(pixel.gamma>=1 for pixel in self.plan.pixels) and not any(l.kind=="nodes" for l in self.plan.layers))
            self.distributed_error = None
        except Exception:
            self.stop_distribution(rotate=True)
            self.arm = self.token()
            self.distributed_error = "Worker pairing, setup or configuration failed; reconnect explicitly"

    def stop_media(self, *, keep_list=False):
        for _, movie in self.movies.values():
            movie.close()
        self.movies.clear()
        self.failed_movies.clear()
        if self.movie:
            self.movie.close()
            self.movie = self.movie_id = None
        if self.shared and not keep_list:
            self.shared.close()
            self.shared = self.shared_id = None
        if self.media_receiver is not None:
            self.media_receiver.close()
        self.media_port = None
        if self.ndi:
            self.ndi.close()
            self.ndi = None
        self.source.reset()

    def open_movie(self, request, limit):
        if request.get("input") == "ndi":
            return ndi.Receiver(self.ndi,request,limit)
        if request.get("input") == "shared":
            directory = self.shared if request.get("listing") == self.shared_id else None
            return shared_video.Receiver(directory,request,limit)
        if request.get("input") == "camera":
            index = request.get("camera")
            items = self.cameras.items if self.cameras else []
            device = items[index][1] if type(index) is int and 0 <= index < len(items) else None
            request = {**request, "_device": device}
        return video.FileVideo(request, limit)

    def update_movies(self, settings):
        commands = settings.get("_session_movies")
        if not isinstance(commands, dict) or commands.get("token") != self.source.token:
            commands = {}
        commands = commands.get("files")
        if not isinstance(commands, dict):
            commands = {}
        names = dict.fromkeys(l.source for l in self.plan.layers if l.source)
        frames = []
        errors = []
        for slot, name in enumerate(names):
            # Each page updates one slot, so a stale page cannot overwrite
            # commands for the other three. Accept older pages' combined form.
            req = commands.get(name)
            item = settings.get(f"_session_movie_{slot}")
            if isinstance(item, dict) and item.get("token") == self.source.token and item.get("name") == name:
                req = item.get("command")
            key = req.get("id") if isinstance(req, dict) else None
            previous, movie = self.movies.get(name, (None,None))
            if movie and previous != key:
                movie.close()
                del self.movies[name]
                movie = None
            frame = None
            if isinstance(key, str) and key:
                failed, reason = self.failed_movies.get(name, (None, None))
                if failed == key:
                    errors.append(f"{name}: {reason}")
                else:
                    if not movie:
                        movie = self.open_movie(req, 127)
                        self.movies[name] = (key,movie)
                    try:
                        movie.pause(req.get("paused") is True)
                        frame = movie.poll()
                    except ValueError as exc:
                        reason = str(exc) or "Decoder stopped"
                        errors.append(f"{name}: {reason}")
                        self.failed_movies[name] = (key, reason)
                        movie.close()
                        del self.movies[name]
            frames.append(frame)
        self.media_error = "Lost source: " + ", ".join(errors) if errors else None
        # Empty atlas slots are transparent. With nothing underneath, give
        # control back to the desk instead of taking ownership of black.
        if self.plan.loss == "layer":
            ready = any(frames) or any(layer.kind != "stream" for layer in self.plan.layers)
        else:
            ready = all(frames)
        if not ready and self.source.frame is not None:
            self.arm = self.token()
        self.source.frame = atlas(frames) if ready else None

    def update_source(self, settings, seconds):
        required = bool(self.plan and any(layer.kind == "stream" for layer in self.plan.layers))
        if not required:
            return False
        discovery = settings.get("_session_ndi")
        if (isinstance(discovery,dict) and discovery.get("token") == self.source.token
                and isinstance(discovery.get("id"),str) and discovery["id"] != self.ndi_id):
            self.ndi_id = discovery["id"]
            if not self.ndi:
                self.ndi = ndi.Directory()
            elif self.ndi.api:
                if not self.ndi.finder:
                    self.ndi.finder = self.ndi.api.NDIlib_find_create_v2(None)
                self.ndi.until = time.monotonic()+3
        if self.ndi:
            self.ndi.refresh()
        listing = settings.get("_session_shared")
        if (isinstance(listing,dict) and listing.get("token") == self.source.token
                and isinstance(listing.get("id"),str) and listing["id"] != self.shared_id):
            self.shared_id = listing["id"]
            if self.shared:
                self.shared.close()
            self.shared = shared_video.Directory()
        scan = settings.get("_session_cameras")
        if (isinstance(scan, dict) and scan.get("token") == self.source.token
                and scan.get("id") != self.scan_id and isinstance(scan.get("id"),str)):
            self.scan_id = scan["id"]
            self.cameras = video.CameraList()
        if self.plan.stream_input == "multiple":
            self.update_movies(settings)
            return True
        if self.plan.stream_input == "file":
            request = settings.get("_session_video")
            if (not isinstance(request, dict) or request.get("token") != self.source.token
                    or not isinstance(request.get("id"), str) or not request["id"]):
                if self.movie:
                    self.stop_media(keep_list=True)
                    self.arm = self.token()
                return True
            if request["id"] != self.movie_id:
                if self.movie:
                    self.movie.close()
                self.arm = self.token()
                self.source.frame = None
                self.media_error = None
                self.movie_id = request["id"]
                limit = 1024 if self.plan.renderer == "cpu" else media_ingest.MAX_SIDE
                self.movie = self.open_movie(request, limit)
            try:
                self.movie.pause(request.get("paused") is True)
                self.source.frame = self.movie.poll()
            except ValueError as exc:
                self.stop_media(keep_list=True)
                self.arm = self.token()
                self.media_error = str(exc)
            return True
        if self.plan.stream_input == "browser":
            if self.source.step(settings.get("_session_frame"), seconds):
                self.arm = self.token()
            return True
        try:
            raw = settings.get("_session_media_receiver")
            requested = tracking_port(raw, self.source.token)
            if self.media_port is not None and requested != self.media_port:
                self.stop_media()
                self.arm = self.token()
                return True
            if isinstance(raw, dict) and raw.get("token") == self.source.token and requested is None:
                raise ValueError("invalid native media request")
            if requested is None:
                return True
            if self.media_receiver is None:
                raise ValueError("native media receiver unavailable")
            if self.media_port is None:
                self.media_receiver.configure(requested, self.source.token)
                self.media_port = requested
                self.media_error = None
            frame = self.media_receiver.poll(seconds)
            if self.source.step(frame or {}, seconds):
                self.stop_media()
                self.arm = self.token()
                self.media_error = "Native media lease expired; restart receiver explicitly"
        except (OSError, ValueError):
            self.stop_media()
            self.arm = self.token()
            self.media_error = "Native media unavailable, disconnected or invalid; restart receiver explicitly"
        return True

    def tracked_places(self, raw):
        binds = self.plan.external
        by_marker = parse_places(raw, tuple(marker for _, marker in binds))
        return {unit: tuple(num((1 if axis > 0 else -1) * by_marker[marker][abs(axis)-1] + offset,
                                -WORLD_LIMIT, WORLD_LIMIT)
                           for axis, offset in zip(self.plan.tracking_axes, self.plan.tracking_offset))
                for unit, marker in binds}

    def stop_tracking(self):
        if self.receiver is not None:
            self.receiver.close()
        self.lost = None
        self.tracking_port = None
        self.tracking_request = None
        self.tracking.reset()

    def update_tracking(self, settings, seconds):
        required = bool(self.plan and self.plan.external)
        try:
            requested = tracking_request(settings.get("_session_tracking"), self.tracking.token) if required else None
            if self.tracking_request is not None and requested != self.tracking_request:
                self.stop_tracking()
                self.arm = self.token()
                return required
            if not required or requested is None or self.receiver is None:
                return required
            if isinstance(requested, psn.PSNConfig):
                markers = tuple(marker for _, marker in self.plan.external)
                self.receiver.configure_psn(requested, self.tracking.token, markers)
                self.tracking_port = requested.port
            else:
                self.receiver.configure(requested, self.tracking.token)
                self.tracking_port = requested
            self.tracking_request = requested
            self.tracking_error = None
            # Repeated or competing datagrams cannot refresh a lease.
            frames = self.receiver.poll()
            for frame in frames or [{}]:
                previous, requested_token = self.tracking.frame, self.tracking.token
                last_seq = self.tracking.sequence
                if self.tracking.step(frame, seconds):
                    if previous and self.plan.on_loss != "release" and not frame:
                        self.lost = (previous, seconds)
                        self.tracking.token = requested_token
                        self.tracking.sequence = last_seq
                    else:
                        self.stop_tracking()
                        self.arm = self.token()
                    break
        except (OSError, ValueError):
            self.stop_tracking()
            self.tracking_error = "Tracking settings invalid or receiver unavailable/overloaded; restart explicitly"
            self.arm = self.token()
        return required

    def step(self, settings, rig, seconds):
        mapping = settings.get("mapping")
        config = settings.get("_session_config")
        if not isinstance(config, str) or len(config) != 32 or any(c not in "0123456789abcdef" for c in config):
            config = None
        signature = json.dumps([settings.get("_file_source") or mapping, rig, config], sort_keys=True, separators=(",", ":"), allow_nan=False)
        if signature != self.signature:
            self.signature = signature
            if self.shader_token and self.gpu_worker:
                self.gpu_worker.close()
                self.gpu_worker = None
            self.shader_token = None
            self.shader_allowed = False
            self.arm = self.token()
            self.stop_distribution()
            self.distributed_error = None
            self.stop_media()
            self.media_error = None
            self.geometry.reset()
            self.stop_tracking()
            self.tracking_error = None
            self.plan = None
            self.use_gpu = False
            self.pending_gpu = False
            self.renderer_reason = None
            self.error = None
            self.catalogue = rig_summary(rig)
            try:
                if settings.get("_file_source") == "missing":
                    raise ValueError("Check LUMORA_PIXEL_MEDIA and the saved mapping file")
                if mapping is None:
                    raise ValueError("No mapping configured")
                self.plan = make_plan(mapping, rig, external="_file_source" in settings)
                self.source.parse = (media_ingest.validate_frame if self.plan.stream_input == "tcp"
                                     else lambda raw: parse_raster(raw, STREAM_SIDE))
                # Preflight the largest possible full frame and its release.
                # A pixel key is known without rendering a throwaway CPU frame.
                keys = {(pixel.unit, channel):65535 for pixel in self.plan.pixels
                        for channel in pixel.channels if channel is not None}
                whole = packet(keys, {})
                for message in (whole,packet({},keys)):
                    if len(json.dumps(message,separators=(",",":")).encode())>=MAX_PACKET:
                        batch_records(message,2**64-1)
                if any(l.kind=="shader" for l in self.plan.layers):
                    self.shader_token = self.token()
                    if self.gpu_worker:
                        self.gpu_worker.close()
                        self.gpu_worker = None
                self.select_renderer()
                if self.plan.renderer == "distributed":
                    self.distributed_token = self.token()
            except (ValueError, TypeError) as error:
                self.plan = None
                self.error = str(error)
        if self.shader_token and not self.shader_allowed and settings.get("_session_shader")==self.shader_token:
            self.shader_allowed = True
            self.arm = self.token()
            self.select_renderer()
        if self.pending_gpu and not self.held:
            self.arm = self.token()
            self.select_renderer()
        self.update_distribution(settings,mapping)
        if self.plan and any(l.kind=="nodes" for l in self.plan.layers):
            inputs = nodes.controls(settings.get("_look",{}))
            for layer in self.plan.layers:
                if layer.kind=="nodes":
                    layer.raster.inputs = inputs
            if self.coordinator:
                self.coordinator.inputs = inputs
        requires_source = self.update_source(settings, seconds)
        requires_geometry = bool(self.plan and self.plan.desk_ids)
        if requires_geometry and self.geometry.step(settings.get("_session_geometry"), seconds):
            self.arm = self.token()
        requires_tracking = self.update_tracking(settings, seconds)
        tracked, gain = self.tracking.frame, 1.
        if tracked:
            self.lost = None
        elif self.lost:
            tracked, lost_at = self.lost
            if self.plan.on_loss == "fade":
                gain = clamp(1-(seconds-lost_at)/self.plan.fade_seconds)
                if gain == 0:
                    tracked = None
                    self.stop_tracking()
                    self.arm = self.token()
        source_ready = ((not requires_source or self.source.frame is not None)
                        and (not requires_geometry or self.geometry.frame is not None)
                        and (not requires_tracking or tracked is not None))
        if not source_ready and settings.get("_session_arm") == self.arm:
            self.arm = self.token()
        places = {**(self.geometry.frame or {}), **(tracked or {})}
        if self.plan and self.coordinator is not None and (source_ready or not self.held):
            try:
                values, preview = render(self.plan, seconds, self.source.frame, places, coordinator=self.coordinator,
                                         cache=self.render_cache)
                self.distributed_ready = True
            except Exception:
                # All or nothing: no shard has any path to the engine. Release
                # now rather than delaying release with a replacement CPU frame.
                self.stop_distribution(rotate=True)
                self.distributed_error = "Incomplete, invalid or late distributed frame; output released; reconnect explicitly"
                self.arm = self.token()
                values, preview = {}, []
        elif self.plan and self.plan.renderer == "distributed" and self.held:
            # A stopped worker session or lost source must release without a CPU render.
            values, preview = {}, []
        elif self.shader_token and not self.use_gpu:
            values,preview = {},[]
        elif self.plan and self.use_gpu:
            try:
                if self.shader_token:
                    self.gpu_worker.clock = (seconds,settings.get("_look",{}).get("tempo",12000)/100)
                values, preview = render(self.plan, seconds, self.source.frame, places, self.gpu_worker)
            except Exception:
                # Never replace live GPU output with CPU values under the old arm.
                self.use_gpu = False
                self.renderer_reason = "GPU render failed; output released; explicitly rearm CPU"
                self.arm = self.token()
                if self.shader_token:
                    self.block_shader()
                    values,preview = {},[]
                else:
                    values, preview = render(self.plan, seconds, self.source.frame, places)
        else:
            values, preview = render(self.plan, seconds, self.source.frame, places) if self.plan else ({}, [])
        if self.was_armed and settings.get("_session_arm") != self.arm:
            # Release invalidates the previously accepted capability as well.
            self.arm = self.token()
        requires_distribution = bool(self.plan and self.plan.renderer == "distributed")
        if requires_distribution and not self.distributed_ready and settings.get("_session_arm") == self.arm:
            self.arm = self.token()
        armed = bool(self.plan and (not self.shader_token or self.use_gpu) and not self.pending_gpu and source_ready
                     and (not requires_distribution or self.distributed_ready)
                     and settings.get("_session_arm") == self.arm)
        if gain != 1. and self.plan:
            for pixel in self.plan.pixels:
                for i,channel in enumerate(pixel.channels):
                    key = (pixel.unit,channel)
                    if key in values:
                        off = 65535 if (channel in pixel.inverted if pixel.spectra is not None
                                        else pixel.complement and i<3) else 0
                        values[key] = round(off+(values[key]-off)*gain)
            preview = [row[:3]+[round(v*gain) for v in row[3:]] for row in preview]
        wanted = values if armed else {}
        try:
            # Once the engine has acknowledged a dictionary, the encoder
            # validates its keys. Avoid constructing a second, unused JSON delta.
            change = None if self.indexed else packet(wanted, self.held)
        except ValueError as error:
            self.error = str(error)
            self.arm = self.token()
            wanted = {}
            armed = False
            change = packet(wanted, self.held)
        self.was_armed = armed
        status = {"arm": self.arm, "configuration": config, "armed": armed, "error": self.error,
                  "pixels": len(self.plan.pixels) if self.plan else 0, "preview": preview if len(preview) <= MAX_PREVIEW else
                      [preview[i * (len(preview) - 1) // (MAX_PREVIEW - 1)] for i in range(MAX_PREVIEW)],
                  "shader": self.shader_token if not self.shader_allowed else None,
                  "renderer": {"requested": self.plan.renderer if self.plan else None,
                               "effective": ("distributed" if self.distributed_ready else "gpu" if self.use_gpu else "blocked" if self.shader_token else "cpu") if self.plan else None,
                               "reason": (self.distributed_error or (None if self.distributed_ready else "CPU preview only; connect all render workers")) if requires_distribution else self.renderer_reason,
                               "pending": self.pending_gpu or (requires_distribution and not self.distributed_ready)},
                  "distributed": {"required": requires_distribution, "ready": self.distributed_ready,
                                  "token": self.distributed_token, "error": self.distributed_error,
                                  "workers": self.coordinator.status() if self.coordinator else [],
                                  "frame_ms": self.coordinator.last_ms if self.coordinator else None},
                  # The page holds only the reference of a mapping kept in a file.
                  "file": {"pixel_file": settings["_file_source"], "renderer": self.plan.renderer,
                           "stream_input": self.plan.stream_input, "loss": self.plan.loss,
                           "sources": list(dict.fromkeys(l.source for l in self.plan.layers if l.source)),
                           "axes": list(self.plan.tracking_axes), "offset": list(self.plan.tracking_offset)}
                          if self.plan and "_file_source" in settings else None,
                  "rig": self.catalogue, "source": {**self.source.status(requires_source),
                            "input": self.plan.stream_input if requires_source else None,
                            "listing": self.shared_id,
                            "ndi_names": [n.decode("utf8","replace") for n in self.ndi.items] if self.ndi else [],
                            "ndi_status": self.ndi.message if self.ndi else "",
                            "senders": [name[:80] for name,_ in self.shared.items] if self.shared else [],
                            "shared": self.shared.message if self.shared else "",
                            "cameras": [name[:80] for name,_ in self.cameras.items] if self.cameras else [],
                            "scan": self.cameras.message if self.cameras else "",
                            "port": self.media_port, "error": self.media_error,
                            "size": list(self.source.frame[:2]) if self.source.frame is not None else None},
                  "geometry": {**self.geometry.status(requires_geometry),
                               "ids": list(self.plan.desk_ids) if requires_geometry else []},
                  "tracking": {**self.tracking.status(requires_tracking),
                               "ids": [marker for _, marker in self.plan.external] if requires_tracking else [],
                               "port": self.tracking_port,
                               "protocol": (getattr(self.tracking_request,"protocol","psn") if isinstance(self.tracking_request, psn.PSNConfig)
                                            else "json" if self.tracking_request is not None else None),
                               "endpoint": ({"interface": self.tracking_request.interface,
                                             "sender": self.tracking_request.sender, "group": self.tracking_request.group}
                                            if isinstance(self.tracking_request, psn.PSNConfig) else None),
                               "error": self.tracking_error}}
        return change, wanted, status

    def accepted(self, wanted):
        self.held = wanted


class Engine:
    """One bounded JSON request per line on the loopback engine connection."""
    def __init__(self):
        raw = os.environ.get("LUMORA_ENGINE")
        if not raw:
            raise SystemExit("Install and start pixelmap from Lumora")
        address = json.loads(raw)
        self.socket = socket.create_connection(("127.0.0.1", address["port"]), timeout=2)
        self.connection = self.socket.makefile("rb")
        self.batch_id = 0
        # A v40 hello also works with older engines. Only the authenticated
        # welcome can opt this connection into LPX1.
        welcome = self.say({"lumora": 40, "key": address["key"]})
        self.indexed = welcome.get("pixelwire") == "LPX1"
        self.dictionary = None

    def send_pixels(self, message, wanted, held):
        if __package__:
            from . import pixelwire
        else:
            import pixelwire
        if not self.indexed or len(wanted)>pixelwire.MAX_KEYS:
            return self.set_atomic(message)
        if self.dictionary is None:
            if held or not wanted:
                return self.set_atomic(message)
            try:
                dictionary = pixelwire.Dictionary(wanted)
            except ValueError:
                return self.set_atomic(message)
            raw = json.dumps(dictionary.keys,ensure_ascii=False,separators=(",",":")).encode()
            if len(raw)>MAX_BATCH_BYTES:
                return self.set_atomic(message)
            self.epoch = secrets.token_bytes(16)
            self.sequence = 0
            self.binary("PixelMap",raw,epoch=list(self.epoch))
            self.dictionary = dictionary
        frame = pixelwire.encode(self.dictionary,self.epoch,self.sequence+1,wanted,held)
        self.binary("PixelFrame",frame)
        self.sequence += 1
        if not wanted:
            self.dictionary = None

    def binary(self,kind,data,**meta):
        header = encode_record({"SetBatch":{kind:{"bytes":len(data),**meta}}})
        if self.say_line(header+data)!="Done":
            raise ConnectionError("Pixel frame not acknowledged")

    def say(self, value):
        return self.say_line(encode_record(value))

    def say_line(self, line):
        self.socket.sendall(line)
        line = self.connection.readline(16 * 1024 * 1024 + 1)
        if not line.endswith(b"\n"):
            raise ConnectionError("engine response ended or is too large")
        answer = json.loads(line)
        if "Ok" not in answer:
            raise ConnectionError("engine rejected pixel mapping request")
        return answer["Ok"]

    def set_atomic(self, message):
        line=encode_record(message)
        if len(line)<MAX_PACKET:
            return self.say_line(line)
        self.batch_id += 1
        records=prepare_batch(message,self.batch_id)
        # If any stage fails, main exits and closes the engine connection;
        # every previously accepted pixel value is then released by the engine.
        for _,line in records:
            self.say_line(line)

    def close(self):
        self.connection.close()
        self.socket.close()


def main():
    engine = Engine()
    receiver = TrackingReceiver()
    session = Session(receiver=receiver, media_receiver=media_ingest.Receiver())
    sender = psn.Sender()
    start = time.monotonic()
    rig, settings = [], {}
    next_poll, next_show = 0., 0.
    try:
        while True:
            now = time.monotonic() - start
            if now >= next_poll:
                rig = engine.say({"Ask": "Rig"})["Rig"]
                settings = engine.say({"Ask": "Settings"})["Settings"]
                settings = resolve_mapping(settings)
                next_poll = now + .2
            mapping = settings.get("mapping")
            if isinstance(mapping,dict) and isinstance(mapping.get("layers"),list) and any(
                    isinstance(l,dict) and l.get("kind") in ("nodes","shader") for l in mapping["layers"]):
                settings["_look"] = engine.say({"Ask":"Look"})["Look"]
            msg, wanted, status = session.step(settings, rig, now)
            if wanted != session.held:
                engine.send_pixels(msg,wanted,session.held)
                session.indexed = engine.dictionary is not None
                session.accepted(wanted)
            output = settings.get("_session_psn_out")
            enabled = (isinstance(output,dict) and output.get("enabled") is True
                       and output.get("token")==session.geometry.token and session.geometry.frame)
            active = bool(enabled) and engine.say({"Ask":"Look"})["Look"]["sending"]
            status["psn_out"] = sender.step(output,session.geometry.token,session.geometry.frame,
                                            dict(session.plan.external) if session.plan else {},active)
            if now >= next_show:
                engine.say({"Show": status})
                next_show = now + .25
            time.sleep(.025)
    except KeyboardInterrupt:
        pass
    finally:
        # Disconnect itself removes this plugin's values. Never send to DMX.
        sender.close()
        receiver.close()
        engine.close()
        session.close()


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--store-mapping":
        try:
            print(json.dumps(store_mapping(Path(sys.argv[2]))))
        except (ValueError, OSError, RecursionError) as error:
            sys.exit(str(error))
    else:
        main()
