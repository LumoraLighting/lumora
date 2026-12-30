"""One session-local file decoder. No subprocess work on the lighting thread."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import threading
import time


def programs():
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
            args = command(request, limit)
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
