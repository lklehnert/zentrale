#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
out="${1:-frontend/dist/app}"
target=wasm32-unknown-unknown
test "$(wasm-bindgen --version)" = "wasm-bindgen 0.2.130" || {
    echo "Install wasm-bindgen-cli 0.2.130 to match Cargo.lock" >&2
    exit 1
}
cargo build --locked --release --target "$target" -p zentrale-web
mkdir -p "$out"
wasm-bindgen --target web --no-typescript --out-dir "$out" \
    "${CARGO_TARGET_DIR:-target}/$target/release/zentrale_web.wasm"
gzip -n -9 -f "$out/zentrale_web_bg.wasm"
# The classic browser suite uses the real editor entry while keeping its own homepage.
cp crates/web/index.html "$out/editor.html"
if [ "${2:-}" != editor ]; then cp crates/web/index.html "$out/index.html"; fi
cp crates/web/changes.css crates/web/panel.css crates/web/app.css crates/transcript/patch.css crates/web/start.js crates/web/callback.html crates/web/callback.js "$out/"
