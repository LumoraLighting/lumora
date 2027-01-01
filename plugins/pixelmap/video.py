"""One session-local file decoder. No subprocess work on the lighting thread."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import threading
import time


def programs():
    bundled = os.environ.get("LUMORA_VIDEO_BIN")
    if bundled and "LUMORA_FFMPEG" not in os.environ:
        pair = [Path(bundled) / name for name in ("ffmpeg", "ffprobe")]
        if all(p.is_file() and os.access(p, os.X_OK) for p in pair):
            return tuple(map(str, pair))
    binary = shutil.which(os.environ.get("LUMORA_FFMPEG", "ffmpeg"))
    if binary:
        probe = Path(binary).with_name("ffprobe.exe" if os.name == "nt" else "ffprobe")
        if probe.is_file():
            return binary, str(probe)
    raise ValueError("Install ffmpeg with ffprobe and set LUMORA_FFMPEG to its executable")


def command(request, limit):
    path = request.get("path")
    if (not isinstance(path, str) or not path or path.replace("\\", "/").startswith("//")
            or not Path(path).is_absolute() or not Path(path).is_file()):
        raise ValueError("Choose an absolute local video file")
    width, height = request.get("width"), request.get("height")
    if any(type(x) is not int or not 1 <= x <= limit for x in (width, height)):
        raise ValueError(f"Choose a frame size from 1 to {limit}")
    start = request.get("seconds", 0)
    if type(start) not in (int, float) or not 0 <= start <= 86400:
        raise ValueError("Choose a position in seconds from 0 to 86400")
    ffmpeg, probe = programs()
    # Restrict demuxers too. A playlist may reference other files or URLs.
    source = ["-protocol_whitelist", "file", "-format_whitelist",
              "mov,matroska,webm,avi,mpeg,mpegts,flv,ogg", "-i", path]
    result = subprocess.run([probe, "-v", "error", "-select_streams", "v:0",
                             "-show_entries", "stream=width,height", "-of", "json",
                             *source], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                            check=True, timeout=4)
    try:
        stream = json.loads(result.stdout)["streams"][0]
        w, h = stream["width"], stream["height"]
        if type(w) is not int or type(h) is not int:
            raise ValueError
    except (ValueError, KeyError, IndexError, TypeError):
        raise ValueError("Cannot read video dimensions") from None
    if not (0 < w <= 3840 and 0 < h <= 2160):
        raise ValueError("Video exceeds 3840 × 2160")
    crop = request.get("crop") or [0, 0, w, h]
    if (not isinstance(crop, list) or len(crop) != 4
            or any(type(i) is not int or i < 0 for i in crop)):
        raise ValueError("Use crop x, y, width, height in pixels")
    x, y, cw, ch = crop
    if not cw or not ch or x + cw > w or y + ch > h:
        raise ValueError("Crop is outside the picture")
    filters = f"fps=30,crop={cw}:{ch}:{x}:{y}:exact=1,scale={width}:{height}"
    loop = ["-stream_loop", "-1"] if request.get("loop") is True else []
    return [ffmpeg, "-nostdin", "-v", "error", *loop, "-ss", str(start),
            "-noautorotate", *source, "-map", "0:v:0", "-an", "-sn", "-dn",
            "-vf", filters, "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"]


class FileVideo:
    def __init__(self, request, limit):
        self.stop = threading.Event()
        self.paused = False
        self.latest = None
        self.error = None
        self.process = None
        self.started = time.monotonic()
        self.thread = threading.Thread(target=self.read, args=(request, limit), daemon=True)
        self.thread.start()

    def read(self, request, limit):
        try:
            live = request.get("input") in ("camera", "network")
            args = live_command(request, limit) if live else command(request, limit)
            w, h = request["width"], request["height"]
            if self.stop.is_set():
                return
            with subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                  stdin=subprocess.DEVNULL, shell=False) as proc:
                self.process = proc
                try:
                    while not self.stop.is_set():
                        if self.paused and self.latest:
                            if proc.poll() is not None or self.stop.wait(.03):
                                break
                            continue
                        before = time.monotonic()
                        raw = proc.stdout.read(w*h*4)
                        if len(raw) != w*h*4:
                            break
                        # Pause may arrive while a read is in flight.
                        if not self.paused or self.latest is None:
                            self.latest = (time.monotonic(), (w, h, raw))
                        if not live:
                            self.stop.wait(max(0, 1/30 - (time.monotonic() - before)))
                finally:
                    if proc.poll() is None:
                        proc.kill()
            self.error = "Video ended or decoder stopped"
        except ValueError as exc:
            self.error = str(exc)
        except (OSError, subprocess.SubprocessError):
            self.error = "Cannot open or decode local video"

    def poll(self):
        if self.error:
            raise ValueError(self.error)
        latest = self.latest
        now = time.monotonic()
        if latest is None:
            if now - self.started > 6:
                self.close()
                raise ValueError("Video startup timed out")
            return None
        if not self.paused and now - max(latest[0], self.started) > 1.25:
            self.close()
            raise ValueError("Video stalled")
        return latest[1]

    def pause(self, paused):
        if self.paused and not paused:
            self.started = time.monotonic()
        self.paused = paused

    def close(self):
        self.stop.set()
        if self.process is not None and self.process.poll() is None:
            try:
                self.process.kill()
            except ProcessLookupError:
                pass


def cameras(system):
    """Return display labels and capture arguments. Never accept device paths from a show."""
    import re
    if system == "linux":
        return [(p.name, ["-f", "v4l2", "-i", str(p)])
                for p in sorted(Path("/dev").glob("video[0-9]*"))
                if re.fullmatch("video[0-9]+", p.name) and p.is_char_device()]
    if system not in ("darwin", "win32"):
        return []
    mac = system == "darwin"
    kind = "avfoundation" if mac else "dshow"
    result = subprocess.run([programs()[0], "-nostdin", "-f", kind,
                             "-list_devices", "true", "-i", "" if mac else "dummy"],
                            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                            timeout=5, stdin=subprocess.DEVNULL)
    found = []
    for line in result.stderr.decode("utf8", "replace").splitlines():
        if mac and "audio devices" in line.lower():
            break
        if mac:
            match = re.search(r"\[(\d+)\] (.+)$", line)
            if match:
                found.append((match[2], ["-f", kind, "-i", match[1]+":none"]))
        else:
            match = re.search(r'"([^"]+)"\s+\(video\)', line)
            if match:
                found.append((match[1], ["-f", kind, "-i", "video="+match[1]]))
    return found[:32]


class CameraList:
    def __init__(self):
        self.items = []
        self.message = "Listing cameras…"
        threading.Thread(target=self.scan, daemon=True).start()

    def scan(self):
        import sys
        try:
            self.items = cameras(sys.platform)
            self.message = "" if self.items else "No cameras found"
        except (ValueError, OSError, subprocess.SubprocessError):
            self.message = "Camera list unavailable. Check ffmpeg and system permissions."


def network(address):
    import re
    from urllib.parse import urlsplit
    invalid = "Use rtsp, srt or udp without credentials, queries or fragments"
    if not isinstance(address, str) or not re.fullmatch(
            r"(rtsp|srt|udp)://[A-Za-z0-9_.:-]+(/[A-Za-z0-9_./-]*)?", address):
        raise ValueError(invalid)
    parts = urlsplit(address)
    try:
        port = parts.port
    except ValueError:
        raise ValueError(invalid) from None
    if (not parts.hostname or port == 0 or len(address) > 1024
            or (parts.scheme != "rtsp" and (not port or parts.path))):
        raise ValueError(invalid)
    allowed = {"rtsp":"rtp,tcp,udp", "srt":"srt", "udp":"udp"}[parts.scheme]
    return ["-protocol_whitelist", allowed, "-fflags", "nobuffer", "-i", address]


def live_command(request, limit):
    width, height = request.get("width"), request.get("height")
    if any(type(x) is not int or not 1 <= x <= limit for x in (width, height)):
        raise ValueError("Invalid live frame size")
    if request["input"] == "camera":
        device = request.get("_device")
        if not device:
            raise ValueError("List and select a camera first")
        source = device
    else:
        source = network(request.get("address"))
    return [programs()[0], "-nostdin", "-v", "error", *source,
            "-map", "0:v:0", "-an", "-sn", "-dn", "-vf", f"scale={width}:{height}",
            "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"]
