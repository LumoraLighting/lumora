set -eu
python3 -m unittest discover -s tests -v
python3 tools/gen_vectors.py --check
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
