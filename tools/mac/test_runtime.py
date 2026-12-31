"""Offline checks for a staged runtime. Run by fetch.sh before publishing it."""
import base64
import json
import os
from pathlib import Path
import runpy
import socket
import subprocess
import sys
import tarfile
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
RUNTIME = Path(sys.argv.pop(1)).resolve()
os.environ["LUMORA_FFMPEG"] = str(RUNTIME / "bin/ffmpeg")
video = runpy.run_path(str(ROOT / "plugins/pixelmap/video.py"))


class Runtime(unittest.TestCase):
    def test_corrupt_cache(self):
        script = ROOT / "tools/mac/fetch.sh"
        parts = json.loads(script.with_name("parts.json").read_text())
        with tempfile.TemporaryDirectory() as folder:
            cache = Path(folder) / "cache"
            cache.mkdir()
            (cache / Path(parts["python"]["url"]).name).write_bytes(b"damaged")
            result = subprocess.run(["bash", script, "--offline", folder],
                                    capture_output=True, timeout=10)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(b"SHA-256 mismatch", result.stderr)
            self.assertFalse((Path(folder) / "runtime").exists())

    def test_inputs(self):
        for scheme in ("udp", "rtsp", "srt"):
            with self.subTest(scheme=scheme), socket.socket() as sock:
                sock.bind(("127.0.0.1", 0))
                port = sock.getsockname()[1]
                sock.close()
                cmd = video["live_command"](dict(input="network", width=2, height=2,
                    address=f"{scheme}://127.0.0.1:{port}"), 16)
                with subprocess.Popen(cmd, stderr=subprocess.PIPE, stdout=subprocess.DEVNULL) as reader:
                    try:
                        _, error = reader.communicate(timeout=1)
                    except subprocess.TimeoutExpired:
                        reader.kill()
                        reader.communicate()
                        continue
                    self.assertEqual(scheme, "rtsp", error)
                    self.assertIn(b"Connection refused", error)

    def test_av1(self):
        # Two locally generated solid red AV1 frames in WebM.
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "red.webm"
            path.write_bytes(base64.b64decode("GkXfo59ChoEBQveBAULygQRC84EIQoKEd2VibUKHgQJChYECGFOAZwEAAAAAAAQHEU2bdLpNu4tTq4QVSalmU6yBoU27i1OrhBZUrmtTrIHWTbuMU6uEElTDZ1OsggMkTbuMU6uEHFO7a1OsggPx7AEAAAAAAABZAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAVSalmsCrXsYMPQkBNgIxMYXZmNjMuMS4xMDBXQYxMYXZmNjMuMS4xMDBEiYhAUIAAAAAAABZUrmtCSK4BAAAAAAACP9eBAXPFiMZWweSBoezvnIEAIrWcg3VuZIiBAIaFVl9BVjGDgQEj44OEAfygVeCQsIEQuoEQmoECVbCEVbmBAVXugQDsAQAAAAAAAAIAAGOikIEADAAKCgAAAAGf+f/zAIDsAQAAAAAAAdUAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAElTDZ/5zc59jwIBnyJlFo4dFTkNPREVSRIeMTGF2ZjYzLjEuMTAwc3PZY8CLY8WIxlbB5IGh7O9nyKRFo4dFTkNPREVSRIeXTGF2YzYzLjEuMTAwIGxpYmFvbS1hdjFnyKFFo4hEVVJBVElPTkSHkzAwOjAwOjAwLjA2NjAwMDAwMAAfQ7Z1xeeBAKOmgQAAgAoKAAAAAZ/5//MAgDIUEACugAACQAAAAHidiYEfZV1DiZijmIEAIQAyEjADwIAAAAbAAAACgAAAgAB2kBxTu2uRu4+zgQC3iveBAfGCA6fwgQM="))
            cmd = video["command"](dict(path=str(path), width=2, height=2), 16)
            pixels = subprocess.check_output(cmd, timeout=5)
            self.assertEqual(len(pixels), 32)
            self.assertGreater(pixels[0], 240)

    def test_companion(self):
        licences = (ROOT / "LICENCES.md").read_text()
        with tarfile.open(ROOT / "plugins/companion/lumora.tgz") as archive:
            notices = archive.extractfile("pkg/LICENSE").read().decode()
        for line in notices.splitlines():
            if line.startswith("Packages: "):
                for package in line[10:].split(", "):
                    self.assertIn(package, licences)
        lock = json.loads((ROOT / "plugins/companion/module/package-lock.json").read_text())
        base = lock["packages"]["node_modules/@companion-module/base"]
        self.assertIn("@companion-module/base@" + base["version"], licences)

    def test_no_python_test_extensions(self):
        self.assertFalse(list((RUNTIME / "python").rglob("*test*.so")))


if __name__ == "__main__":
    unittest.main()
