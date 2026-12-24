#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
# The transition library has no external crates. The host image only needs rustc.
rustc --edition=2021 --crate-name zentrale_engine --crate-type=staticlib -O -Cpanic=abort \
    crates/engine/src/lib.rs -o backend/agent/libzentrale_engine.a
# Go hashes local headers but not externally linked archives. Make a change
# to the Rust implementation invalidate the Go build and test cache too.
digest=$(sha256sum backend/agent/libzentrale_engine.a)
printf '/* %s */\n' "$digest" >backend/agent/libzentrale_engine.h
