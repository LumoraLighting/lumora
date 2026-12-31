#!/bin/bash
# Called by fetch.sh after verification. FFmpeg's makefiles need a path without spaces.
set -euo pipefail
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
export LC_ALL=C SOURCE_DATE_EPOCH=1704067200
source_archive=$1
dest=$2
build=$(mktemp -d /private/tmp/lumora-ffmpeg.XXXXXXXX)
trap 'rm -rf "$build"' EXIT
tar -xf "$source_archive" --strip-components 1 -C "$build"
mkdir -p "$dest"
cd "$build"
./configure --prefix=/usr --arch=arm64 --target-os=darwin \
    --disable-autodetect --disable-network --disable-doc --disable-debug \
    --disable-everything --disable-ffplay --disable-shared --enable-static \
    --enable-gpl --enable-version3 --enable-ffmpeg --enable-ffprobe \
    --enable-avfoundation --enable-indev=avfoundation \
    --enable-protocol=file,pipe --enable-muxer=rawvideo --enable-encoder=rawvideo \
    --enable-demuxer=mov,matroska,avi,mpegps,mpegts,flv,ogg \
    --enable-parser=h264,hevc,vp8,vp9,av1,mpeg4video,mpegvideo,mjpeg \
    --enable-decoder=rawvideo,h264,hevc,vp8,vp9,av1,mpeg4,mpeg1video,mpeg2video,mjpeg,prores,theora,flv,png \
    --enable-filter=fps,crop,scale,format,buffer,buffersink --enable-zlib
grep -q '^#define CONFIG_AVFOUNDATION_INDEV 1' config_components.h
install -m 644 COPYING.GPLv3 "$dest/../licences/FFmpeg-GPLv3.txt"
make -j"$(sysctl -n hw.logicalcpu)" ffmpeg ffprobe
for name in ffmpeg ffprobe; do
    install -m 755 "$name" "$dest/$name"
    otool -L "$dest/$name" | awk 'NR > 1 && $1 !~ "^/(usr/lib|System/Library)/" {print; exit 1}'
done
