#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
dest=${1:-backend/agent}
mkdir -p "$dest"
cargo build --locked --release -p zentrale-engine
cp "${CARGO_TARGET_DIR:-target}/release/libzentrale_engine.a" "$dest/"
cd "$dest"
# Go hashes local headers but not externally linked archives. Make a change
# to the Rust implementation invalidate the Go build and test cache too.
digest=$(sha256sum libzentrale_engine.a)
printf '/* %s */\n' "$digest" >libzentrale_engine.h
