"""Optional local texture sharing. Import only after explicit discovery."""
from array import array
import importlib
import sys
import time


def resize(raw, w, h, width, height, bgra=False):
    if len(raw) != w*h*4 or not 1 <= w <= 4096 or not 1 <= h <= 4096:
        raise ValueError("Invalid shared frame")
    if (w,h) == (width,height):
        rgba = bytes(raw)
    else:
        pixels = memoryview(raw).cast("I")
        columns = [x*w//width for x in range(width)]
        rgba = array("I",(pixels[row+x] for y in range(height)
                          for row in [(y*h//height)*w] for x in columns)).tobytes()
    if bgra:
        swapped = bytearray(rgba)
        swapped[0::4], swapped[2::4] = rgba[2::4], rgba[0::4]
        rgba = bytes(swapped)
    return width,height,rgba


class SpoutContext:
    """The plugin polls all receivers on one thread with one current context."""
    owner = None
    users = 0

    @classmethod
    def acquire(cls, client):
        if not cls.users:
            if not client.createOpenGL():
                client.closeOpenGL()
                raise ValueError("Cannot create Spout OpenGL context")
            cls.owner = client
        cls.users += 1

    @classmethod
    def release(cls):
        cls.users -= 1
        if not cls.users:
            owner, cls.owner = cls.owner, None
            owner.closeOpenGL()


class Directory:
    def __init__(self, system=sys.platform):
        self.items = []
        self.message = ""
        self.directory = None
        self.mac = system == "darwin"
        if system not in ("darwin","win32"):
            self.message = "Syphon requires macOS and Spout requires Windows"
            return
        try:
            self.api = importlib.import_module("syphon" if self.mac else "SpoutGL")
            if self.mac:
                self.directory = self.api.SyphonServerDirectory()
                # Both .servers and explicit updates pump the Cocoa run loop.
                self.directory.run_loop_interval = 0.0
                self.items = [(f"{s.app_name} · {s.name}", s) for s in self.directory.servers]
            else:
                with self.api.SpoutReceiver() as receiver:
                    self.items = [(s,s) for s in receiver.getSenderList()]
            self.items = self.items[:32]
            if not self.items:
                self.message = "No shared pictures found. Start a sender and list again."
        except ImportError:
            self.message = "Install syphon-python==0.2.0" if self.mac else "Install SpoutGL==0.1.2"
        except Exception:
            self.message = "Shared video discovery failed"

    def close(self):
        if self.directory:
            self.directory.close()
            self.directory = None


class Receiver:
    def __init__(self, directory, request, limit):
        self.client = None
        self.context = False
        self.error = None
        self.frame = None
        self.seen = time.monotonic()
        self.width, self.height = request.get("width"),request.get("height")
        self.directory = directory
        index = request.get("sender")
        maximum = min(limit,256)
        if any(type(n) is not int or not 1 <= n <= maximum for n in (self.width,self.height)):
            self.error = f"Choose shared output width and height from 1 to {maximum}."
            return
        if not directory or type(index) is not int or not 0 <= index < len(directory.items):
            self.error = "Choose a sender from the current shared picture list."
            return
        self.sender = directory.items[index][1]
        try:
            if directory.mac:
                self.client = directory.api.SyphonMetalClient(self.sender)
            else:
                self.client = directory.api.SpoutReceiver()
                SpoutContext.acquire(self.client)
                self.context = True
                self.client.setReceiverName(self.sender)
        except Exception:
            self.close()

    def read(self):
        c = self.client
        if self.directory.mac:
            if self.directory.directory:
                self.directory.directory.update_run_loop()
            if not c.is_valid:
                raise ValueError("Sender closed")
            if not c.has_new_frame:
                return None
            texture = c.new_frame_image
            w,h = texture.width(),texture.height()
            if not 1 <= w <= 4096 or not 1 <= h <= 4096:
                raise ValueError("Unsupported texture")
            raw = importlib.import_module("syphon.utils.raw")
            data = raw.copy_mtl_texture_to_bytes(texture)
            return resize(data,w,h,self.width,self.height,texture.pixelFormat()==80)
        if self.sender not in c.getSenderList():
            raise ValueError("Sender closed")
        w,h = c.getSenderWidth(),c.getSenderHeight()
        if not w or not h:
            c.receiveImage(None,0x1908,False,0)
            return None
        if not 1 <= w <= 4096 or not 1 <= h <= 4096:
            raise ValueError("Unsupported texture")
        data = bytearray(w*h*4)
        if not c.receiveImage(data,0x1908,False,0) or c.isUpdated() or not c.isFrameNew():
            return None
        return resize(data,w,h,self.width,self.height)

    def poll(self):
        if self.error:
            raise ValueError(self.error)
        try:
            frame = self.read() if self.client else None
            if frame:
                self.seen = time.monotonic()
                self.frame = frame
            if not self.client or time.monotonic()-self.seen > 1.25:
                raise ValueError("No current frame")
            return self.frame
        except Exception:
            raise ValueError("Shared video lost. List again and choose a sender.") from None

    def pause(self, paused):
        pass

    def close(self):
        client, self.client = self.client, None
        if client:
            try:
                client.stop() if self.directory.mac else client.releaseReceiver()
            except Exception:
                pass
        if self.context:
            self.context = False
            SpoutContext.release()
