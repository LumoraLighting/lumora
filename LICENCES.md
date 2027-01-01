# Lumora for Apple silicon

Lumora, its desk, engine and bundled first-party plugins are distributed under [GPL-3.0-only](LICENSE). The [Lumora source](https://github.com/LumoraLighting/lumora) includes the build scripts. Use the tag matching the download. The exact build inputs and SHA-256 values are in [parts.json](tools/mac/parts.json).

## Python

[CPython 3.13.18](https://www.python.org/ftp/python/3.13.18/Python-3.13.18.tar.xz) comes from [python-build-standalone 20261215](https://github.com/astral-sh/python-build-standalone/releases/tag/20261215), aarch64-apple-darwin, PGO and LTO. It includes the PSF licence and historical CNRI, BeOpen and CWI terms in LICENSE.txt. The app uses the interpreter and standard library, without pip, Tk, IDLE, test suites or development files. The following libraries are linked into the interpreter or its extensions. Their notices travel with the runtime in `licences/`. The upstream [source inventory](https://github.com/astral-sh/python-build-standalone/blob/20261215/pythonbuild/downloads.json) and the archive's PYTHON.json identify the versions and linked libraries.

| Library and source | Version | Licence |
|---|---|---|
| [bzip2](https://sourceware.org/pub/bzip2/bzip2-1.0.8.tar.gz) | 1.0.8 | bzip2 |
| [Expat](https://github.com/libexpat/libexpat/releases/tag/R_2_11_0) | 2.11.0 | MIT |
| [libffi](https://github.com/libffi/libffi/releases/tag/v3.8.3) | 3.8.3 | MIT |
| [liblzma from XZ](https://github.com/tukaani-project/xz/releases/tag/v5.8.5) | 5.8.5 | 0BSD |
| [libuuid](https://sourceforge.net/projects/libuuid/files/libuuid-1.0.3.tar.gz) | 1.0.3 | BSD-3-Clause |
| [mpdecimal](https://astral-sh.github.io/mirror/files/mpdecimal-4.0.0.tar.gz) | 4.0.0 | BSD-2-Clause |
| [OpenSSL, libssl and libcrypto](https://github.com/openssl/openssl/releases/tag/openssl-3.5.10) | 3.5.10 | Apache-2.0 |
| [SQLite](https://www.sqlite.org/2026/sqlite-autoconf-3550000.tar.gz) | 3.55.0 | Public domain |

## FFmpeg

[FFmpeg 9.1 source](https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz) builds ffmpeg and ffprobe, with libavcodec, libavdevice, libavfilter, libavformat, libavutil, libswresample and libswscale linked statically. [The build](tools/mac/ffmpeg.sh) enables GPL and version 3, giving GPL-3.0-or-later. See [FFmpeg licensing](https://ffmpeg.org/legal.html). Distribute the matching source archive and build scripts with the release. The binaries use only macOS frameworks and system libraries at runtime. macOS supplies zlib, libedit, ncurses and the other system dependencies. These are not redistributed. The build host uses zstd to unpack Python.

Additional static libraries for video input are [dav1d 1.6.0](https://code.videolan.org/videolan/dav1d/-/tree/1.6.0) (BSD-2-Clause, AV1) and [SRT 1.5.7](https://github.com/Haivision/srt/tree/v1.5.7) (MPL-2.0, unencrypted streams). SRT includes [UDT code](https://github.com/Haivision/srt/blob/v1.5.7/srtcore/api.cpp) (BSD-3-Clause, as shipped in SRT 1.5.7). The UDT, SRT and dav1d notices travel with the runtime. Include these source archives with FFmpeg when distributing. The build host needs CMake, Meson and Ninja. It builds [pkgconf 3.0.11](https://distfiles.ariadne.space/pkgconf/pkgconf-3.0.11.tar.xz) (ISC) for configuration only.

## Companion

The module in plugins/companion/lumora.tgz includes the following packages. See pkg/LICENSE in the archive for notices.

- @companion-module/base@1.12.1 — MIT (https://registry.npmjs.org/@companion-module/base/-/base-1.12.1.tgz)
- ajv@8.20.0 — MIT (https://github.com/ajv-validator/ajv)
- colord@2.14.1 — MIT (https://github.com/omgovich/colord)
- ejson@2.2.3 — MIT (https://github.com/primus/ejson)
- eventemitter3@4.0.7 — MIT (https://github.com/primus/eventemitter3)
- eventemitter3@5.0.4 — MIT (https://github.com/primus/eventemitter3)
- fast-deep-equal@3.1.3 — MIT (https://github.com/epoberezkin/fast-deep-equal)
- json-schema-traverse@1.0.0 — MIT (https://github.com/epoberezkin/json-schema-traverse)
- fast-uri@3.1.9 — BSD-3-Clause (https://github.com/fastify/fast-uri)
- mimic-fn@3.1.0 — MIT (https://github.com/sindresorhus/mimic-fn)
- p-timeout@3.2.0 — MIT (https://github.com/sindresorhus/p-timeout)
- nanoid@3.3.20 — MIT (https://github.com/ai/nanoid)
- p-finally@1.0.0 — MIT (https://github.com/sindresorhus/p-finally)
- p-queue@6.6.2 — MIT (https://github.com/sindresorhus/p-queue)
- p-timeout@4.1.0 — MIT (https://github.com/sindresorhus/p-timeout)
- require-from-string@2.0.2 — MIT (https://github.com/floatdrop/require-from-string)
- tslib@2.9.1 — 0BSD (https://github.com/Microsoft/tslib)

## Rust libraries

The desk and engine link the [Rust standard library](https://github.com/rust-lang/rust/tree/1.101.0/library) (MIT OR Apache-2.0). The tested Mac toolchain is Rust 1.101.0, commit 4fe83d837. For builds with another toolchain, use the version and commit from `rustc -Vv` for the matching library source.

Normal dependencies for the Apple silicon target at the versions in [Cargo.lock](Cargo.lock). Links point to the source packages. See [README](README.md#licences-of-libraries) for the project's licence choices, including the Mozilla root certificate data.

| Source | Version | Licence expression |
|---|---|---|
| [base64](https://crates.io/api/v1/crates/base64/0.23.1/download) | 0.23.1 | MIT OR Apache-2.0 |
| [bitflags](https://crates.io/api/v1/crates/bitflags/1.3.2/download) | 1.3.2 | MIT/Apache-2.0 |
| [bitflags](https://crates.io/api/v1/crates/bitflags/2.13.2/download) | 2.13.2 | MIT OR Apache-2.0 |
| [block2](https://crates.io/api/v1/crates/block2/0.6.2/download) | 0.6.2 | MIT |
| [bytes](https://crates.io/api/v1/crates/bytes/1.12.2/download) | 1.12.2 | MIT |
| [cfg-if](https://crates.io/api/v1/crates/cfg-if/1.0.5/download) | 1.0.5 | MIT OR Apache-2.0 |
| [constant_time_eq](https://crates.io/api/v1/crates/constant_time_eq/0.6.2/download) | 0.6.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 |
| [core-foundation](https://crates.io/api/v1/crates/core-foundation/0.10.1/download) | 0.10.1 | MIT OR Apache-2.0 |
| [core-foundation-sys](https://crates.io/api/v1/crates/core-foundation-sys/0.8.7/download) | 0.8.7 | MIT OR Apache-2.0 |
| [coreaudio-rs](https://crates.io/api/v1/crates/coreaudio-rs/0.13.0/download) | 0.13.0 | MIT/Apache-2.0 |
| [coremidi](https://crates.io/api/v1/crates/coremidi/0.9.2/download) | 0.9.2 | MIT |
| [coremidi-sys](https://crates.io/api/v1/crates/coremidi-sys/3.2.1/download) | 3.2.1 | MIT |
| [cpal](https://crates.io/api/v1/crates/cpal/0.16.0/download) | 0.16.0 | Apache-2.0 |
| [crc32fast](https://crates.io/api/v1/crates/crc32fast/1.5.6/download) | 1.5.6 | MIT OR Apache-2.0 |
| [dasp_sample](https://crates.io/api/v1/crates/dasp_sample/0.11.0/download) | 0.11.0 | MIT OR Apache-2.0 |
| [equivalent](https://crates.io/api/v1/crates/equivalent/1.0.3/download) | 1.0.3 | Apache-2.0 OR MIT |
| [flate2](https://crates.io/api/v1/crates/flate2/1.1.11/download) | 1.1.11 | MIT OR Apache-2.0 |
| [getrandom](https://crates.io/api/v1/crates/getrandom/0.2.17/download) | 0.2.17 | MIT OR Apache-2.0 |
| [getrandom](https://crates.io/api/v1/crates/getrandom/0.4.4/download) | 0.4.4 | MIT OR Apache-2.0 |
| [hashbrown](https://crates.io/api/v1/crates/hashbrown/0.17.2/download) | 0.17.2 | MIT OR Apache-2.0 |
| [http](https://crates.io/api/v1/crates/http/1.6.0/download) | 1.6.0 | MIT OR Apache-2.0 |
| [httparse](https://crates.io/api/v1/crates/httparse/1.10.1/download) | 1.10.1 | MIT OR Apache-2.0 |
| [indexmap](https://crates.io/api/v1/crates/indexmap/2.15.0/download) | 2.15.0 | Apache-2.0 OR MIT |
| [itoa](https://crates.io/api/v1/crates/itoa/1.0.19/download) | 1.0.19 | MIT OR Apache-2.0 |
| [jiff](https://crates.io/api/v1/crates/jiff/1.1.1/download) | 1.1.1 | Unlicense OR MIT |
| [jiff-core](https://crates.io/api/v1/crates/jiff-core/1.1.1/download) | 1.1.1 | Unlicense OR MIT |
| [libc](https://crates.io/api/v1/crates/libc/0.2.192/download) | 0.2.192 | MIT OR Apache-2.0 |
| [log](https://crates.io/api/v1/crates/log/0.4.35/download) | 0.4.35 | MIT OR Apache-2.0 |
| [lumora-desk](desk) | 0.1.0 | GPL-3.0-only |
| [lumora-engine](engine) | 0.1.0 | GPL-3.0-only |
| [mach2](https://crates.io/api/v1/crates/mach2/0.4.3/download) | 0.4.3 | BSD-2-Clause OR MIT OR Apache-2.0 |
| [memchr](https://crates.io/api/v1/crates/memchr/2.8.4/download) | 2.8.4 | Unlicense OR MIT |
| [memoffset](https://crates.io/api/v1/crates/memoffset/0.9.1/download) | 0.9.1 | MIT |
| [midir](https://crates.io/api/v1/crates/midir/0.10.4/download) | 0.10.4 | MIT |
| [nix](https://crates.io/api/v1/crates/nix/0.32.0/download) | 0.32.0 | MIT |
| [objc2](https://crates.io/api/v1/crates/objc2/0.6.5/download) | 0.6.5 | MIT |
| [objc2-audio-toolbox](https://crates.io/api/v1/crates/objc2-audio-toolbox/0.3.2/download) | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| [objc2-core-audio](https://crates.io/api/v1/crates/objc2-core-audio/0.3.2/download) | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| [objc2-core-audio-types](https://crates.io/api/v1/crates/objc2-core-audio-types/0.3.2/download) | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| [objc2-core-foundation](https://crates.io/api/v1/crates/objc2-core-foundation/0.3.2/download) | 0.3.2 | Zlib OR Apache-2.0 OR MIT |
| [objc2-encode](https://crates.io/api/v1/crates/objc2-encode/4.1.0/download) | 4.1.0 | MIT |
| [objc2-foundation](https://crates.io/api/v1/crates/objc2-foundation/0.3.2/download) | 0.3.2 | MIT |
| [once_cell](https://crates.io/api/v1/crates/once_cell/1.21.4/download) | 1.21.4 | MIT OR Apache-2.0 |
| [percent-encoding](https://crates.io/api/v1/crates/percent-encoding/2.3.2/download) | 2.3.2 | MIT OR Apache-2.0 |
| [proc-macro2](https://crates.io/api/v1/crates/proc-macro2/1.0.107/download) | 1.0.107 | MIT OR Apache-2.0 |
| [quote](https://crates.io/api/v1/crates/quote/1.0.47/download) | 1.0.47 | MIT OR Apache-2.0 |
| [ring](https://crates.io/api/v1/crates/ring/0.17.14/download) | 0.17.14 | Apache-2.0 AND ISC |
| [roxmltree](https://crates.io/api/v1/crates/roxmltree/0.21.3/download) | 0.21.3 | MIT OR Apache-2.0 |
| [rustls](https://crates.io/api/v1/crates/rustls/0.23.49/download) | 0.23.49 | Apache-2.0 OR ISC OR MIT |
| [rustls-pki-types](https://crates.io/api/v1/crates/rustls-pki-types/1.16.0/download) | 1.16.0 | MIT OR Apache-2.0 |
| [rustls-webpki](https://crates.io/api/v1/crates/rustls-webpki/0.103.17/download) | 0.103.17 | ISC |
| [serde](https://crates.io/api/v1/crates/serde/1.0.230/download) | 1.0.230 | MIT OR Apache-2.0 |
| [serde_core](https://crates.io/api/v1/crates/serde_core/1.0.230/download) | 1.0.230 | MIT OR Apache-2.0 |
| [serde_derive](https://crates.io/api/v1/crates/serde_derive/1.0.230/download) | 1.0.230 | MIT OR Apache-2.0 |
| [serde_json](https://crates.io/api/v1/crates/serde_json/1.0.157/download) | 1.0.157 | MIT OR Apache-2.0 |
| [socket2](https://crates.io/api/v1/crates/socket2/0.6.7/download) | 0.6.7 | MIT OR Apache-2.0 |
| [subtle](https://crates.io/api/v1/crates/subtle/2.6.1/download) | 2.6.1 | BSD-3-Clause |
| [syn](https://crates.io/api/v1/crates/syn/2.0.119/download) | 2.0.119 | MIT OR Apache-2.0 |
| [syn](https://crates.io/api/v1/crates/syn/3.0.10/download) | 3.0.10 | MIT OR Apache-2.0 |
| [typed-path](https://crates.io/api/v1/crates/typed-path/0.13.0/download) | 0.13.0 | MIT OR Apache-2.0 |
| [unicode-ident](https://crates.io/api/v1/crates/unicode-ident/1.0.27/download) | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| [untrusted](https://crates.io/api/v1/crates/untrusted/0.9.0/download) | 0.9.0 | ISC |
| [ureq](https://crates.io/api/v1/crates/ureq/3.6.1/download) | 3.6.1 | MIT OR Apache-2.0 |
| [ureq-proto](https://crates.io/api/v1/crates/ureq-proto/0.7.3/download) | 0.7.3 | MIT OR Apache-2.0 |
| [utf8-zero](https://crates.io/api/v1/crates/utf8-zero/0.8.1/download) | 0.8.1 | MIT OR Apache-2.0 |
| [webpki-roots](https://crates.io/api/v1/crates/webpki-roots/1.0.12/download) | 1.0.12 | CDLA-Permissive-2.0 |
| [zeroize](https://crates.io/api/v1/crates/zeroize/1.9.2/download) | 1.9.2 | Apache-2.0 OR MIT |
| [zeroize_derive](https://crates.io/api/v1/crates/zeroize_derive/1.5.0/download) | 1.5.0 | Apache-2.0 OR MIT |
| [zip](https://crates.io/api/v1/crates/zip/9.10.1/download) | 9.10.1 | MIT |
| [zlib-rs](https://crates.io/api/v1/crates/zlib-rs/0.6.10/download) | 0.6.10 | Zlib |
| [zmij](https://crates.io/api/v1/crates/zmij/1.0.23/download) | 1.0.23 | MIT |
