"""Check the bundle layout everywhere and an offline build on Apple silicon."""
import http.client
import json
import os
from pathlib import Path
import platform
import plistlib
import re
import subprocess
import tempfile
import time
import unittest
import xml.etree.ElementTree as ET


ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / "tools/mac"
OUT = ROOT / "target/mac"


class MacApp(unittest.TestCase):
    def test_layout_and_versions(self):
        info = plistlib.loads((TOOLS / "Info.plist").read_bytes())
        version = re.search(r'^version = "([^"]+)"', (ROOT / "desk/Cargo.toml").read_text(),
                            re.MULTILINE).group(1)
        self.assertEqual(info["CFBundleShortVersionString"], version)
        self.assertEqual(info["CFBundleVersion"], version)
        self.assertEqual(info["CFBundleExecutable"], "Lumora")
        self.assertTrue(info["LSUIElement"])
        self.assertRegex(info["LSMinimumSystemVersion"], r"^\d+\.\d+$")
        for permission in ("LocalNetwork", "Camera", "Microphone"):
            self.assertIn("Lumora", info["NS" + permission + "UsageDescription"])
        self.assertTrue(ET.parse(TOOLS / "icon.svg").getroot().tag.endswith("svg"))
        build = (TOOLS / "app.sh").read_text()
        for item in ("Contents/MacOS", "Contents/Resources", info["CFBundleIconFile"],
                     "runtime", "profiles", "gels", "plugins", "lumora-play", "lumora-app"):
            self.assertIn(item, build)
        for folder in ("profiles", "gels", "plugins"):
            self.assertTrue((ROOT / folder).is_dir())

    @unittest.skipUnless(platform.system() == "Darwin" and platform.machine() == "arm64",
                         "requires Apple silicon")
    def test_local_app(self):
        if not (OUT / "runtime/bin/ffmpeg").exists():
            self.skipTest("prepare the verified runtime with tools/mac/fetch.sh first")
        subprocess.run(["bash", TOOLS / "app.sh", "--offline"], cwd=ROOT, check=True)
        app = OUT / "Lumora.app"
        subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True)
        for item in ("runtime/bin/ffprobe", "runtime/python/bin/python3", "Lumora.icns",
                     "plugins/pixelmap/plugin.json", "gels", "profiles"):
            self.assertTrue((app / "Contents/Resources" / item).exists(), item)
        minimum = plistlib.loads((app / "Contents/Info.plist").read_bytes())["LSMinimumSystemVersion"]
        for binary in (app / "Contents/MacOS").iterdir():
            load = subprocess.check_output(["otool", "-l", binary], text=True)
            self.assertIn("minos " + minimum, load, binary.name)
        with tempfile.TemporaryDirectory(prefix="Lumora Mac ") as folder:
            home = Path(folder) / ".lumora"
            env = dict(os.environ, HOME=folder, LUMORA_HOME=str(home), LUMORA_NO_BROWSER="1")
            programs = app / "Contents/MacOS"
            child = subprocess.Popen([programs / "Lumora"], env=env, stdin=subprocess.DEVNULL)
            try:
                for _ in range(300):
                    if (home / "file").exists():
                        break
                    self.assertIsNone(child.poll())
                    time.sleep(.05)
                port = int((home / "file").read_text())
                status = subprocess.check_output([programs / "lumora-app", "status"], env=env)
                self.assertEqual(status.decode().strip(), f"{port} false")
                connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
                connection.request("GET", "/")
                self.assertIn(b"New show", connection.getresponse().read())
                connection.close()
                connection.request("POST", "/command", json.dumps({"lines": ["q!"]}),
                                   {"Origin": f"http://127.0.0.1:{port}"})
                self.assertIn(b"Closing Lumora", connection.getresponse().read())
                connection.close()
                self.assertEqual(child.wait(timeout=10), 0)
                self.assertFalse((home / "file").exists())
                self.assertIn("Desk stopped", (home / "logs/lumora.log").read_text())
            finally:
                if child.poll() is None:
                    child.terminate()
                    child.wait(timeout=10)
        subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True)
