# Lumora
Open source lighting control for theatre and concerts. GPL-3.0-only.

## Mac preview

[Install Lumora and make your first show](INSTALL.md) on an Apple silicon Mac with macOS 14 or later. The desk starts with output off. Review the network card and destinations before choosing **Start sending**.

## First milestone
Patch 24 Robe iForte LTX units using a verified fixture mode, select them and inspect output in Depence on an isolated network. Start with the offline reference test.

## Design
Separate deterministic playback from client windows. Model fixture identities independently from addresses. Route each calculated frame to an explicit interface and destination. Keep each user's preview isolated from physical output. Reserve public extension points for plugins and multiple AI providers. All core operations must work offline without AI.

## Development
Run bash test.sh with Python 3.9+. Read AGENTS.md before claiming an issue. The reference vector is synthetic. Confirm the manufacturer mode before mapping real fixtures.

## Rust engine
A Cargo workspace with two crates:
- `engine` (`lumora-engine`) plays cues, computes DMX and sends it. It runs as a program of its own and takes messages over a connection on the same computer. `engine/src/wire.rs` describes them.
- `desk` (`lumora-desk`) is for programming: editor, show files, terminal and control page. The program `lumora-play` starts an engine and talks to it. The engine must not depend on the desk.

A plugin is a program of its own, in any language, that connects to the engine beside the desk. `plugins/breathe` is a small one, and `desk/src/plugins.rs` describes how they are installed. `plugins/companion` is a module for Bitfocus Companion, for a Stream Deck and other button panels.

Optional Step 15 reference plugins: [Reference media](plugins/reference-media/README.md) follows local audio/video or an existing timeline, and [Pixel mapping](plugins/pixelmap/README.md) previews and explicitly arms bounded RGBW strip/grid mappings through the engine.

Other programs and AI tools can use the same commands as the user, see [API.md](API.md).

The Python modules in `lumora/` remain the reference for the engine. Needs Rust (stable, with `rustfmt` and `clippy`).
- `bash test.sh` runs everything: Python tests, the vector check, `cargo fmt --check`, `cargo clippy -- -D warnings` and `cargo test`.
- `cargo build` builds everything; `cargo test` runs only the Rust tests.
- Shared test vectors live in `vectors/` and are generated from the Python modules. After changing Python behaviour run `python3 tools/gen_vectors.py` and commit the result. `test.sh` fails if they are out of date. For a new module add `tools/vectors_<name>.py` and `engine/tests/<name>.rs`.

## Licences of libraries
Lumora is GPL-3.0-only, so a library must have a licence that goes with that.
- `jiff` (dates, times and time zones, `desk/src/when.rs`), with its parts `jiff-core`, `jiff-static` and `jiff-tzdb*` (the time zone data for Windows), is under the Unlicense or MIT. Both go with GPLv3.
- `portable-atomic` and `portable-atomic-util`, which `jiff` takes in on some processors, are under Apache-2.0 or MIT. Both go with GPLv3.
- `ureq` (reads the link of the outside calendar, `desk/src/outside_link.rs`), with `ureq-proto`, `utf8-zero`, `http`, `httparse`, `base64`, `percent-encoding` and `once_cell`, is under MIT or Apache-2.0. Both go with GPLv3.
- `rustls` (TLS), with `rustls-pki-types`, is under Apache-2.0, ISC or MIT. `rustls-webpki` and `untrusted` are under ISC, `subtle` under BSD-3-Clause. All go with GPLv3.
- `ring` (the cryptography of `rustls`) is under Apache-2.0 and ISC, with parts from BoringSSL and OpenSSL that its licence files now put under those. They go with GPLv3.
- `webpki-roots` (the root certificates, from Mozilla's list) is under CDLA-Permissive-2.0, a permissive licence for data which only asks that its text goes with the data. It puts no terms on the program that uses it. The Free Software Foundation has not listed it, so that it goes with GPLv3 is our reading.
- `cc`, `find-msvc-tools` and `shlex` only build `ring`, and are under MIT or Apache-2.0.
