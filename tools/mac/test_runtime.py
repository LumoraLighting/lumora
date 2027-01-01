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
import zlib

ROOT = Path(__file__).resolve().parents[2]
RUNTIME = Path(sys.argv.pop(1)).resolve()
os.environ["LUMORA_FFMPEG"] = str(RUNTIME / "bin/ffmpeg")
video = runpy.run_path(str(ROOT / "plugins/pixelmap/video.py"))


# Solid red clips, generated locally with FFmpeg.
CLIPS = {
    ".avi": (
        "eNoL8nRzOybOwOAY5qng4xkcYiHEwJCRUpSTWJaZYcHAwGDaxMCwIpEBDAQ4GRhYIUwGRogIgwOQdGDABCCzHggw"
        "MBSXFOUAMdisssyUYjffABNkdSBz5KBskNktQPwfCGDyDkAI1J+mAWRrQO1yAOuTYACbZYBpt1eon7cE0G4WKN/A"
        "ICWZYRSMglEwCkbBKBgFo2AUjIJRMApGwSgYBSMKlBUUFbgg8UHjDw4MsHEFRiQ2QhyG0QForIEFqDA/JTcHiDJ+"
        "jOBwBY35SAFpTz83f89gtxBekFhiWZqZsZ6hnqGBASS0fjCPpsBRMApGagkBKlZz88syQaOyLWBRxg1AIcatncKQ"
        "IpdRgeFIbwfDVyYWDhFnIHcTsAxJRpQhjJsZBNiB1DaBhMBWths6jQ+lc//kbv+47f5+BoYFEzGEDmAKPUAXArlF"
        "BOKWbQEflN8DDZoH1AnED+YhywUm4JHDoy8ITV9mSoVhAANkZFqAATJS3cKAGKmeAMQiSPw1aPwTaPwnUD4AhpaU"
        "sw=="
    ),
    ".flv": (
        "eNpz8wljZGRgYOAEYgYhBobtDBDAxMCVn+ebWpLokliSyAEU4GDgSCktSizJzM9jsD9qX/N2YkYxA2t5ZkpJBoND"
        "AFQXW0ZqZnpGCUKAtywzJTU/BWgGUGsqg0NGFkScM60oMTcVImYHVcsDVpucn5KanJnC4AAVZWBPzQOJFTEx8Pgk"
        "lqWZGesZ6hkaGDBwpGXmpBZnVgFNqL4AVQvyxSEgUQzlAz3UwqCgIKi2CAi2PjQVBYL1nCuAYG2FrysQZB/K0tLS"
        "0o4TDgSCqA+zuoDgesuVkJCQsD1kaQLZWgd0ATcDgyKIrQR0AYuCgqH9/wNAnhhExhkmw4EukwKT4UGXaYXJCCBk"
        "AFUTbMs="
    ),
    ".mkv": (
        "eNqTcr2/eLFTWyOj03cg/tTI4vS5kcOpqSM3saQovzg70akdKNTayCQR3JDOyAACzIyCvrNLDuxvOeMnf9x3d3fw"
        "6hZRz5VpwWsaF0J4YiHrsoG89767e4A8oZDD6cFrmhh7IVyZ4N1AySamp28gpjEEM1AfgNxzcn/LicebZ2ld39jM"
        "7+Tg29Djk1iWZmasZ6hnaGAQ7ojCLV4yIfaKzPMl/us2Wb43DJaLbPBx6exwSDkANg3kH4cZ+1vSmGdOWgd1def1"
        "Rsbiox1KP3g8IoQaouc0MihtndNcmpfS0cjQ1h8W7xvg6m6i7xnsr+8YHNDcyKj8uLmF8c+C0AcTNjQ67Gp0mNXI"
        "FLqhJXRnI2Pou0YGWFgwMTAkL1rHwMC4ASjAuLVTGEgChRkVGI70djB8ZWLhEHEGcjcB3Z4MczsofB3q97d8WCga"
        "V1w8P/lAQ/qJma6L2139nP1dXINc2lF9Wnwl+UB3MsLl6SfmIyuehGy0Qm5BarpJ+omFros7XEKDHEM8/f1c2icb"
        "GFiBkZ6hmZkBGDDIO28rdTi7v+XA190znjcyLL7VyMDQAHTpZgYBdiC1TSAhsJXthk7jQ+ncP7nbP267v5+BYcFE"
        "DKEDmEIP0IUWz2hkUAQFyraAD8rvgcbMA+oD4gfzQDLOYJnABEyZFIgMFj2tYJkgND2ghDp9f4u5n0Lr7v7NjQzb"
        "u4AZ5GMTk9CHRk4AmAMYwQ=="
    ),
    ".mov": (
        "eNpjYGAQSSupLCgsUVBgYGBigNAMHOWZKalAel1uSmIJAwPjZgYBdiC1TSAhsJXthk7jQ+ncP7nbP267v5+BYcFE"
        "DKEDmEIPMIUYtwV8UH4PNGAeUAcQP5gHEgtMwCKGRV0Qhjpmu9z8/DKgq3NyyzJSGFAA8wsgsZyBkQGEEIARVRU6"
        "34EBL2AColUlRYnZQHZMSTbYTmYspi3H0EmMvQ5wB6ikppQUA2mZ1JziEiQdyxF6mZRyUzITgQyF3BR0v9sAMRdD"
        "/X8wRzcjJacIxMjNyCkqg8QyHPCEAQXyPRLzUnJSgYoYz+Zm5qUBxUXKcsGGIjtTB2ZQCtCg0qIcBWSDuF0SSxLh"
        "5jCopEDMkUkpSk1D8gAPVB8oWhKLS5JygOyrxSXFKUhqjuYWmJQhB5Obm28AOOxB2AEIPYBMD5gKIZ/EsmQzYz1D"
        "PUMDA4XcgtR0E9TQkPgPCoj41OKUYnDCaGho8AMazAKkHRQEwUK8wGCXV2AFiugBTdwAct3WTmGI9YwKDEd6Oxi+"
        "MrFwiDgDuZuQ7WMDamEEuUygILG4AOpgEJYoLgHHIMwTrBAPMIgAPYssDsIyQLFkNDFWKK0BlKtC8gxIPAxkDjou"
        "LknORzJDBZQySlNKQClEYmVxeREDT+gRoMvTYC4HAH5otlk="
    ),
    ".mp4": (
        "eNqNUkFrE0EUfps0tRSFaHMQGnDFHDzE0Gjx5CHgJQcRK1gQBLvNzLZLd7rLzmShnuJB0IMH+wOKt+BFRGk86qE/"
        "Qk/Wm57UgzehfjOb2Ek2io958958896bN+89Iqr6aicOZCSICqQl+LKIl5tENOcnnEO+FMxTRM4bKp+AGJTXVh7N"
        "fqg//Lwofom3Pwaf3hE9f5aD3uehwzzkDG59v/ANAfbgAT7c09jK2hRsit3tnF1xQ0RRiqxDkW4yGqPiF2x9ckiv"
        "Y3LGrSbPLfonFbB2VeJtQb+ntsybxSnR+jnP/3m39SeBGmdKQlZ5KJXl0T/2LcwLFnhQXMEm/34NPE93Dszh0iYL"
        "k9FNGjBuW67iHLW9bRZybePsi2Dbh1JJhQlqp1lj2V2VJdy3kjrZTUI3052uVOsh9K9SSWbZfMSYpX8phf50i9qQ"
        "7ZHFmRte2rl6pdFsNJeWXBHzjeVxj7NHR9jvc8mkaXav17uJwDOQLfe0gU6hlOfcEpAGIr7S2e0/Wcied1w6ePqY"
        "fhZm5irXcXxtvzcLFwedpnLsyXiYsObKukqybgyD60SkMp0afaxkhgS2KICNa64C60xgpaG8iLsH1gc1vqrjTLJU"
        "nciKUQd7Xab0JNwV3EhN5+2uY1ISL45Du4L1IBut2gsVRaarnnE23UE5/FE5fgNGpbod"
    ),
    ".mpeg": (
        "eNpjYGDcpcjAyMB42DidgYFxNwMniKH4/8GDZ0DuA0YpQwbmckZBBub4iUD+ZhYGB9H//x9IANk7GDgYHIA0AwP/"
        "/x9AmlH4k8hS/Zn7C3Z6BSk91fTonrJUSQEozoRDnBmHOAsOcQaG8P8/GkAWCZUUgMyFUMwQigVCMTBMJ0bRdSIU"
        "MYoTVrSPbT///1EwCkbBKBgFo2DIAQAYCAic"
    ),
    ".mpg": (
        "eNpjYGDcpcjAyMB42DidgYFxNwMniKH4/8GDZ0DuA8ZAQwbmckZBBub4iUD+ZhYGB9H//x9IANlbRbqA+oCAcQcD"
        "B4MDA4jD//8HSKb//2fHBiCDUfiTyFL9mfsLdnoFKT3V9OieslRJASjOhEOcGYc4Cw5xBobw/79BFm1tlIfaKFRS"
        "ALIAQjFDKBYIxcAwnSTV10lRzShOgup9bB38/0fBKBgFo2AUjIKBAwBHguNF"
    ),
    ".ogv": (
        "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"
    ),
    ".ts": (
        "eNrVmT1oU1EYhr+ThsY0vdgvP02yaBtx0MXc/qSNrXqj0BRBbHTo4lIk/gxCKhIHS0jAyQpSVIJLsUMnFRuloJNG"
        "HMQtLhVxaEBnUwsiKFzPd+ugYIPfdM+5Q+7NyfK+577Pufc9yVrYA0dbe0HUAWxhg/hZDk8GRefExKVC/rz/dP5y"
        "8eLZfNK8Onfsra3WkbWgB2DFcLSDaMH+mveJrceRnZLaPStBR3sTWuChj8X5PQ0NtGcgGZkCuNZdgr9/kXdhHaD8"
        "sssE35cGgu/9jBx66gUrYtvrMXm9Gr4BAuh2PYMdYAF92Wl/p19u2ZuZsrwQoa/h5QP3XhSeHz+V+Lxvcv7OcqJP"
        "jnu2Ge/YZtz7r3Gp3SyCK9P2x+T4fRmkGXLsT9s/yPZqZfdv/8ErBbK7derYOnnlSWofUED7rhqSAUd79b+1W4Aa"
        "s4oaszpYlKvkzfslcDEzqX6k4DiZWWPkfUiBvJ9YQDJA2kWUoX1YAe15gWTA0T7NYDWoMatBjVlNEauLQ66yOjeL"
        "FBwnM1VG3kcUyPvtJpIBRztnnRlVQPuDHJIB0u6JMlgNacxqSGNW08Tq4zeusvqqjhQcJzOc98iDCuT9g4lkwNHO"
        "WWfGFNC+sYRkwNG+xmA1rDGrYY1ZHae+Wj/Tpq8G/Ih0X9v11U5wo68ecj/vgb4K0gyx++phBbSPbCAZ4PZVGQd9"
        "98UiGq8zEY3XmSP0TvCu5eY7QeDkDFLo2V07qQCr5xpIBthdW4E9vUApg2SA3bV7NWa1V2NWB4jVT9ddZfVuDSk4"
        "7K49qEDeH/UjGWB3bQX29AKvF5AMsLt2VGNWoxqzOkysfou5yupHgRQcdtdOKZD3zVkkA+yurcCentHVRDLA7tox"
        "jVmNaczqqOzawvewTdc2Ejmk+9qua3e70rXTCuQ9XUeaIXbXVmBPz8iZSAbY/w3HNWY1rjGrY/K5KuKWm89V48IS"
        "UnDYfXVcgbyXEckAu68qsKdnVCtIBnh99RdEbx1s"
    ),
}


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

    def test_wrong_download(self):
        # Exercise the real cache path with an offline stand-in for curl.
        src = ROOT / "tools/mac/fetch.sh"
        with tempfile.TemporaryDirectory() as folder:
            here = Path(folder)
            script = here / "fetch.sh"
            text = src.read_text()
            self.assertEqual(text.count("/usr/bin/curl"), 1)
            script.write_text(text.replace("/usr/bin/curl", 'bash "$here/stub.sh"'))
            (here / "parts.json").write_bytes(src.with_name("parts.json").read_bytes())
            (here / "stub.sh").write_text(
                'while [[ $1 != -o ]]; do shift || exit 1; done\n'
                'printf damaged > "$2"\n')
            result = subprocess.run(["bash", script, folder], capture_output=True, timeout=10)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(b"SHA-256 mismatch", result.stderr)
            self.assertFalse(list((here / "cache").iterdir()))

    def test_containers(self):
        with tempfile.TemporaryDirectory() as folder:
            for suffix, encoded in CLIPS.items():
                with self.subTest(suffix=suffix):
                    path = Path(folder) / ("red" + suffix)
                    path.write_bytes(zlib.decompress(base64.b64decode(encoded)))
                    cmd = video["command"](dict(path=str(path), width=2, height=2), 16)
                    pixels = subprocess.check_output(cmd, timeout=5)
                    self.assertGreaterEqual(len(pixels), 16)
                    self.assertGreater(pixels[0], 240)

    def test_library_notices(self):
        notices = (ROOT / "LICENCES.md").read_text()
        for name in ("UDT", "Rust standard library"):
            with self.subTest(name=name):
                self.assertIn(name, notices)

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
