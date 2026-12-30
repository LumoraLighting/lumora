"""Receive-only binding to the separately installed desktop runtime."""
import ctypes as c
import os
from pathlib import Path
import sys
import time

if __package__:
    from .shared_video import resize
else:
    from shared_video import resize


class Source(c.Structure):
    _fields_ = [("name", c.c_char_p), ("url", c.c_char_p)]


class Options(c.Structure):
    _fields_ = [("source", Source), ("colour", c.c_int), ("bandwidth", c.c_int),
                ("fields", c.c_bool), ("name", c.c_char_p)]


class Frame(c.Structure):
    _fields_ = [("width", c.c_int), ("height", c.c_int), ("format", c.c_uint32),
                ("rate", c.c_int), ("denominator", c.c_int), ("aspect", c.c_float),
                ("scan", c.c_int), ("timecode", c.c_int64), ("data", c.c_void_p),
                ("stride", c.c_int), ("metadata", c.c_char_p), ("stamp", c.c_int64)]


def load():
    path = os.environ.get("LUMORA_NDI_LIBRARY")
    if not path:
        if sys.platform == "win32":
            path = str(Path(os.getenv("NDI_RUNTIME_DIR_V6", "")) / "Processing.NDI.Lib.x64.dll")
        elif sys.platform == "darwin":
            path = "/usr/local/lib/libndi.dylib"
        else:
            path = "/usr/local/lib/libndi.so.6"
    if not Path(path).is_absolute():
        raise OSError("Absolute runtime path required")
    lib = c.CDLL(path)
    ptr = c.c_void_p
    signatures = {
        "initialize": (c.c_bool,), "destroy": (None,),
        "find_create_v2": (ptr,ptr), "find_destroy": (None,ptr),
        "find_get_current_sources": (c.POINTER(Source),ptr,c.POINTER(c.c_uint32)),
        "recv_create_v3": (ptr,c.POINTER(Options)), "recv_destroy": (None,ptr),
        "recv_capture_v3": (c.c_int,ptr,c.POINTER(Frame),ptr,ptr,c.c_uint32),
        "recv_free_video_v2": (None,ptr,c.POINTER(Frame))}
    for name, (result,*args) in signatures.items():
        fn = getattr(lib,"NDIlib_"+name)
        fn.restype,fn.argtypes = result,args
    return lib


class Directory:
    def __init__(self):
        self.items = []
        self.message = ""
        self.finder = None
        self.api = None
        self.until = time.monotonic()+3
        try:
            api = load()
            if api.NDIlib_initialize():
                self.api = api
                self.finder = api.NDIlib_find_create_v2(None)
        except (OSError,AttributeError):
            pass
        if not self.finder:
            self.message = "Install the desktop runtime and set LUMORA_NDI_LIBRARY"

    def refresh(self):
        if not self.finder:
            return
        count = c.c_uint32()
        rows = self.api.NDIlib_find_get_current_sources(self.finder,c.byref(count))
        # Copy names before the next finder call invalidates native storage.
        self.items = [bytes(rows[i].name) for i in range(min(count.value,32))
                      if rows and rows[i].name]
        self.message = "Searching…" if not self.items else ""
        if time.monotonic() >= self.until:
            self.api.NDIlib_find_destroy(self.finder)
            self.finder = None
            if not self.items:
                self.message = "No senders found"

    def close(self):
        if self.finder:
            self.api.NDIlib_find_destroy(self.finder)
            self.finder = None
        if self.api:
            self.api.NDIlib_destroy()
            self.api = None


class Receiver:
    def __init__(self, directory, request, limit):
        self.handle = None
        self.frame = None
        self.last = time.monotonic()
        self.w,self.h = request.get("width"),request.get("height")
        name = request.get("ndi_name")
        if (directory and isinstance(name,str) and name.encode() in directory.items
                and all(type(n) is int and 1 <= n <= min(limit,256) for n in (self.w,self.h))):
            self.api = directory.api
            options = Options(Source(name.encode(),None),0,100,False,b"Lumora pixel mapping")
            self.handle = self.api.NDIlib_recv_create_v3(c.byref(options))

    def pause(self, paused):
        pass

    def poll(self):
        if not self.handle:
            raise ValueError("Select an available sender")
        frame = Frame()
        kind = self.api.NDIlib_recv_capture_v3(self.handle,c.byref(frame),None,None,0)
        if kind == 1:
            try:
                w,h = frame.width,frame.height
                fmt = frame.format.to_bytes(4,"little")
                if (not frame.data or not 1 <= w <= 4096 or not 1 <= h <= 4096
                        or not w*4 <= frame.stride <= 65536 or fmt not in (b"BGRA",b"BGRX")):
                    raise ValueError("Unsupported video frame")
                raw = b"".join(c.string_at(frame.data+y*frame.stride,w*4) for y in range(h))
                self.frame = resize(raw,w,h,self.w,self.h,True)
                if fmt == b"BGRX":
                    rgba = bytearray(self.frame[2])
                    rgba[3::4] = bytes([255])*(self.w*self.h)
                    self.frame = self.w,self.h,bytes(rgba)
                self.last = time.monotonic()
            finally:
                self.api.NDIlib_recv_free_video_v2(self.handle,c.byref(frame))
        if kind == 4 or time.monotonic()-self.last > (1.25 if self.frame else 5):
            raise ValueError("Network picture lost. Select and start again.")
        return self.frame

    def close(self):
        if self.handle:
            self.api.NDIlib_recv_destroy(self.handle)
            self.handle = None
