#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
dest=${1:-backend/agent}
mkdir -p "$dest"
cargo build --locked --release -p zentrale-engine --features host
cp "${CARGO_TARGET_DIR:-target}/release/libzentrale_engine.a" "$dest/"
if [ "$#" -eq 0 ]; then
    cargo build --locked --release -p zentrale-worker --bin codex-worker --features fixture
    cp "${CARGO_TARGET_DIR:-target}/release/codex-worker" "$dest/codex-worker-fixture"
fi
cd "$dest"
# Go hashes local headers but not externally linked archives. Make a change
# to the Rust implementation invalidate the Go build and test cache too.
set -- libzentrale_engine.a
if [ -f codex-worker-fixture ]; then set -- "$@" codex-worker-fixture; fi
digest=$(sha256sum "$@")
printf '/* %s */\n' "$digest" >libzentrale_engine.h
