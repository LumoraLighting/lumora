#!/bin/bash
# Build inputs only. Nothing here runs when Lumora starts.
set -euo pipefail
[[ $(uname -s) == Darwin && $(uname -m) == arm64 ]] || { echo "Build on an Apple silicon Mac" >&2; exit 1; }
command -v zstd >/dev/null || { echo "Building requires zstd to unpack Python" >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd)
offline=false
if [[ ${1:-} == --offline ]]; then offline=true; shift; fi
out=${1:-"$here/../../target/mac"}
mkdir -p "$out/cache"
out=$(cd "$out" && pwd)
work=$(mktemp -d "$out/.fetch.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
part() { /usr/bin/plutil -extract "$1" raw -o - "$here/parts.json"; }
fetch() {
    local url expected file
    url=$(part "$1.url") || exit 1
    expected=$(part "$1.sha256") || exit 1
    file="$out/cache/${url##*/}"
    if [[ ! -f "$file" ]]; then
        if $offline; then echo "Missing cached input" >&2; exit 1; fi
        /usr/bin/curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' --retry 2 -o "$work/download" "$url" || exit 1
        verify "$work/download" "$expected"
        mv "$work/download" "$file" || exit 1
    else
        verify "$file" "$expected"
    fi
    printf '%s\n' "$file"
}
verify() {
    local sum
    sum=$(/usr/bin/shasum -a 256 < "$1")
    if [[ "${sum%% *}" != "$2" ]]; then
        echo "SHA-256 mismatch for $1" >&2
        exit 1
    fi
}
python_archive=$(fetch python)
ffmpeg_archive=$(fetch ffmpeg)
dav1d_archive=$(fetch dav1d)
srt_archive=$(fetch srt)
pkgconf_archive=$(fetch pkgconf)
zstd -dc "$python_archive" | /usr/bin/tar -xf - -C "$work" python/install python/licenses
mkdir -p "$work/runtime/licences"
for name in cpython bzip2 expat libffi liblzma libuuid mpdecimal openssl-3 sqlite; do
    cp "$work/python/licenses/LICENSE.$name.txt" "$work/runtime/licences/"
done

# Stage a relocatable interpreter and standard library only. Keep the licence.
mkdir -p "$work/runtime/python/bin" "$work/runtime/python/lib"
cp -P "$work/python/install/bin/python3" "$work/python/install/bin/python3.13" "$work/runtime/python/bin/"
lib="$work/runtime/python/lib/python3.13"
mv "$work/python/install/lib/python3.13" "$lib"
rm -rf "$lib"/{test,tkinter,idlelib,turtledemo,ensurepip,site-packages,venv} "$lib"/config-* "$lib"/lib-dynload/{_tkinter,_test,_ctypes_test,_xxtestfuzz,xxsubtype,_dbm}*
find "$lib" \( -name __pycache__ -o -name tests -o -name test \) -type d -prune -exec rm -rf {} +
"$work/runtime/python/bin/python3" -I -B -c 'import json, ssl, struct, socket, subprocess, threading, asyncio, ctypes, sqlite3, uuid, xml.parsers.expat'
/usr/bin/otool -L "$work/runtime/python/bin/python3" "$lib"/lib-dynload/*.so |
    awk '/^\t/ && $1 !~ "^/(usr/lib|System/Library)/" {print; exit 1}'
bash "$here/ffmpeg.sh" "$ffmpeg_archive" "$work/runtime/bin" "$dav1d_archive" "$srt_archive" "$pkgconf_archive"
"$work/runtime/python/bin/python3" -I -B "$here/test_runtime.py" "$work/runtime"
# Publish only after all checks have succeeded.
if [[ -e "$out/runtime" ]]; then mv "$out/runtime" "$work/previous"; fi
mv "$work/runtime" "$out/runtime"
