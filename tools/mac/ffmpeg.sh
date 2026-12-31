#!/bin/bash
# Called by fetch.sh after verification. FFmpeg's makefiles need a path without spaces.
set -euo pipefail
export MACOSX_DEPLOYMENT_TARGET=14.0
export LC_ALL=C SOURCE_DATE_EPOCH=1704067200
source_archive=$1
dest=$2
build=$(mktemp -d /private/tmp/lumora-ffmpeg.XXXXXXXX)
trap 'rm -rf "$build"' EXIT
tar -xf "$source_archive" --strip-components 1 -C "$build"
mkdir -p "$dest"
cd "$build"
prefix="$build/deps"
for name in dav1d srt pkgconf; do
    mkdir "$name"
    tar -xf "$3" --strip-components 1 -C "$name"
    shift
done
# Only build tools come from PATH. Never link to Homebrew libraries.
export PKG_CONFIG_PATH= PKG_CONFIG_LIBDIR="$prefix/lib/pkgconfig"
export PKG_CONFIG_ALLOW_SYSTEM_CFLAGS=1 PKG_CONFIG_ALLOW_SYSTEM_LIBS=1
(cd pkgconf && ./configure --prefix="$prefix" --disable-shared && make -j4 install)
meson setup dav1d-build dav1d --prefix="$prefix" --libdir=lib --buildtype=release \
    --default-library=static -Denable_tools=false -Denable_tests=false
meson install -C dav1d-build
export CXXFLAGS="-ffile-prefix-map=$build=. -ffile-prefix-map=${build#/private}=."
cmake -S srt -B srt-build -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_BUILD_TYPE=Release \
    -DENABLE_APPS=OFF -DENABLE_ENCRYPTION=OFF -DENABLE_SHARED=OFF -DENABLE_STATIC=ON
cmake --build srt-build -j4 --target install
install -m 644 dav1d/COPYING "$dest/../licences/dav1d.txt"
install -m 644 srt/LICENSE "$dest/../licences/srt.txt"
# Preserve the original UDT redistribution notice included in SRT.
sed -n '/^Copyright (c) 2001/,/SOFTWARE, EVEN IF ADVISED/p' srt/srtcore/api.cpp > "$dest/../licences/UDT.txt"
export PATH="$prefix/bin":/usr/bin:/bin:/usr/sbin:/sbin
./configure --prefix=/usr --arch=arm64 --target-os=darwin \
    --disable-autodetect --enable-network --disable-doc --disable-debug \
    --disable-everything --disable-ffplay --disable-shared --enable-static \
    --enable-gpl --enable-version3 --enable-ffmpeg --enable-ffprobe \
    --enable-avfoundation --enable-indev=avfoundation \
    --pkg-config=pkgconf --pkg-config-flags=--static --extra-libs=-lc++ \
    --enable-libdav1d --enable-libsrt --enable-protocol=file,pipe,udp,tcp,rtp,libsrt --enable-muxer=rawvideo --enable-encoder=rawvideo \
    --enable-demuxer=rtsp,rtp,sdp,mov,matroska,avi,mpegps,mpegvideo,mpegts,flv,ogg \
    --enable-parser=h264,hevc,vp8,vp9,av1,mpeg4video,mpegvideo,mjpeg \
    --enable-decoder=rawvideo,h264,hevc,vp8,vp9,libdav1d,mpeg4,mpeg1video,mpeg2video,mjpeg,prores,theora,flv,png \
    --enable-filter=fps,crop,scale,format,buffer,buffersink --enable-zlib || { tail -50 ffbuild/config.log; exit 1; }
grep -q '^#define CONFIG_AVFOUNDATION_INDEV 1' config_components.h
install -m 644 COPYING.GPLv3 "$dest/../licences/FFmpeg-GPLv3.txt"
make -j"$(sysctl -n hw.logicalcpu)" ffmpeg ffprobe
for name in ffmpeg ffprobe; do
    install -m 755 "$name" "$dest/$name"
    otool -L "$dest/$name" | awk 'NR > 1 && $1 !~ "^/(usr/lib|System/Library)/" {print; exit 1}'
done
