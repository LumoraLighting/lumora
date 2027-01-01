#!/bin/bash
# Test only the installed files copied from the disk. Use its Python too.
set -euo pipefail
cd "$(dirname "$0")/../.."
if [[ ${1:-} == --build ]]; then
    # Install only build-time tools in a private environment, outside the app.
    if [[ ${GITHUB_ACTIONS:-} == true ]]; then
        python3 -m venv target/mac-build-tools
        export PATH="$PWD/target/mac-build-tools/bin:$PATH"
        python3 -m pip --disable-pip-version-check install --only-binary=:all: --require-hashes -r /dev/stdin <<'TOOLS'
meson==1.13.1 --hash=sha256:a00d772ab99f1388b360f9641563927261b27856f61d0f34e3efee791967acf7
ninja==1.13.2 --hash=sha256:fd82e26c0706ad4ab88e5fdd26f3fab0a987a90f810160f6c322e752c6af298b
cmake==3.31.10 --hash=sha256:ad697643a00d9ba85179590a383c4f7401169b55ebf4b8b2938daf28c6bdeb6d
TOOLS
    fi
    cargo fetch --locked --target aarch64-apple-darwin
    bash tools/mac/app.sh
    bash tools/mac/dmg.sh
    shift
fi
version=$(plutil -extract CFBundleShortVersionString raw tools/mac/Info.plist)
image="Lumora-$version-arm64.dmg"
out=${1:-"$PWD/target/mac"}
(cd "$out" && shasum -a 256 -c "$image.sha256")
work=$(mktemp -d)
volume="$work/disk"
mounted=false
cleanup() {
    if $mounted; then hdiutil detach -quiet "$volume" || return; fi
    rm -rf "$work"
}
trap cleanup EXIT
hdiutil attach -quiet -readonly -nobrowse -mountpoint "$volume" "$out/$image"
mounted=true
ditto "$volume/Lumora.app" "$work/Lumora.app"
hdiutil detach -quiet "$volume"
mounted=false
cd "$work"
codesign --verify --deep --strict Lumora.app
export HOME="$work" LUMORA_HOME="$work/.lumora" LUMORA_NO_BROWSER=1
unset LUMORA_FFMPEG
Lumora.app/Contents/Resources/runtime/python/bin/python3 -I -B - <<'PY'
import http.client
import json
import os
from pathlib import Path
import runpy
import struct
import subprocess
import time

app = Path("Lumora.app/Contents").resolve()
resources = app / "Resources"
port = Path(".lumora/file")


def call(path, body=None):
    address = int(port.read_text())
    connection = http.client.HTTPConnection("127.0.0.1", address, timeout=8)
    try:
        connection.request("POST" if body else "GET", path,
                           json.dumps(body) if body else None,
                           {"Origin": f"http://127.0.0.1:{address}"})
        response = connection.getresponse()
        assert response.status == 200, (path, response.status)
        result = json.loads(response.read())
        if result.get("error"):
            raise RuntimeError(f"Desk refused {path}")
        return result
    finally:
        connection.close()


def command(line):
    call("/command", {"lines": [line]})


for first in (True, False):
    desk = subprocess.Popen([app / "MacOS/Lumora"], stdin=subprocess.DEVNULL)
    try:
        for _ in range(300):
            if port.exists():
                break
            assert desk.poll() is None, "desk ended before startup"
            time.sleep(.1)
        assert call("/state")["sending"] is False
        if first:
            call("/start", {"action": "new", "name": "First show"})
            for line in ["patch 1 generic-dimmer 1.1", "f 1", "dimmer 60", "store 1", "save",
                         "plugin breathe on"]:
                command(line)
            for _ in range(100):
                plugins = call("/state")["installed"]
                if any(p["name"] == "breathe" and p["state"] == "running" for p in plugins):
                    break
                time.sleep(.1)
            else:
                raise RuntimeError("Bundled plugin did not connect")
            command("plugin breathe off")
        else:
            show = call("/start", {"action": "list"})["shows"][0]
            assert show["name"] == "First show"
            call("/start", {"action": "open", "file": show["file"]})
            command("c 1")
            assert call("/state")["sending"] is False
        command("q!")
        assert desk.wait(timeout=12) == 0 and not port.exists()
    finally:
        if desk.poll() is None:
            desk.terminate()
            desk.wait(timeout=10)

# A three-frame 4x4 red AVI. No camera, network or system codecs.
p=Path("Test på Mac.avi").resolve()
def chunk(t,data):return t+struct.pack("<I",len(data))+data
def group(t,data):return chunk(b"LIST",t+data)
avih=struct.pack("<14I",33333,1440,0,0,3,0,1,48,4,4,0,0,0,0)
strh=struct.pack("<4s4sIHH8I4h",b"vids",b"DIB ",0,0,0,0,1,30,0,3,48,0,0,0,0,4,4)
strf=struct.pack("<IiiHHIIiiII",40,4,4,1,24,0,48,0,0,0,0)
hdr=group(b"hdrl",chunk(b"avih",avih)+group(b"strl",chunk(b"strh",strh)+chunk(b"strf",strf)))
p.write_bytes(chunk(b"RIFF",b"AVI "+hdr+group(b"movi",chunk(b"00db",bytes([0,0,255])*16)*3)))
os.environ["LUMORA_VIDEO_BIN"] = str(resources / "runtime/bin")
video = runpy.run_path(str(resources / "plugins/pixelmap/video.py"))
cmd = video["command"]({"path": str(p), "width": 2, "height": 2}, 16)
assert Path(cmd[0]).parent == resources / "runtime/bin"
data = subprocess.check_output(cmd, timeout=10)
assert data == bytes([255, 0, 0, 255]) * 12
print("App, dry cue, plugin, reopened show and bundled video verified.")
PY
codesign --verify --deep --strict Lumora.app
