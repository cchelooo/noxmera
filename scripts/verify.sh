#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo test --locked -p noxmera-core --no-default-features
python3 -m py_compile scripts/bundle-macos.py scripts/profile-macos.py scripts/test-metal.py
bash -n scripts/doctor.sh scripts/verify.sh
