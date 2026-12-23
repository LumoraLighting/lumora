# Lumora
Open source lighting control for theatre and concerts. GPL-3.0-only.

## First milestone
Patch 24 Robe iForte LTX units using a verified fixture mode, select them and inspect output in Depence on an isolated network. This repository starts with an offline reference test. It contains no production lighting engine or fixture profile yet.

## Design
Separate deterministic playback from client windows. Model fixture identities independently from addresses. Route each calculated frame to an explicit interface and destination. Keep each user's preview isolated from physical output. Reserve public extension points for plugins and multiple AI providers. All core operations must work offline without AI.

## Development
Run bash test.sh with Python 3.9+. Read AGENTS.md before claiming an issue. The reference vector is synthetic. Confirm the manufacturer mode before mapping real fixtures.

## Rust engine
The engine is a Cargo workspace with the library crate `engine` (`lumora-engine`). The Python modules in `lumora/` remain the reference. Needs Rust (stable, with `rustfmt` and `clippy`).
- `bash test.sh` runs everything: Python tests, the vector check, `cargo fmt --check`, `cargo clippy -- -D warnings` and `cargo test`.
- `cargo build` builds the library; `cargo test` runs only the Rust tests.
- Shared test vectors live in `vectors/` and are generated from the Python modules. After changing Python behaviour run `python3 tools/gen_vectors.py` and commit the result. `test.sh` fails if they are out of date. For a new module add `tools/vectors_<name>.py` and `engine/tests/<name>.rs`.
