#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
out="${1:-frontend/dist/app}"
target=wasm32-unknown-unknown
test "$(wasm-bindgen --version)" = "wasm-bindgen 0.2.130" || {
    echo "Install wasm-bindgen-cli 0.2.130 to match Cargo.lock" >&2
    exit 1
}
# Remove unused Kit code across crate boundaries in the browser bundle.
CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
    cargo build --locked --release --target "$target" -p zentrale-web
# Separate capped module, loaded only when a chat contains a TikZ picture.
CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
    cargo rustc --locked --release --target "$target" -p zentrale-tikz -- -C link-arg=--max-memory=100663296
mkdir -p "$out"
cp "${CARGO_TARGET_DIR:-target}/$target/release/zentrale_tikz.wasm" "$out/"
cp crates/web/tikz-worker.js "$out/"
wasm-bindgen --target web --no-typescript --out-dir "$out" \
    "${CARGO_TARGET_DIR:-target}/$target/release/zentrale_web.wasm"
for wasm in "$out/zentrale_web_bg.wasm" "$out/zentrale_tikz.wasm"; do
    if command -v brotli >/dev/null 2>&1; then
        brotli -q 9 -f "$wasm"
    else
        node -e '
            const { readFileSync, writeFileSync } = require("node:fs");
            const { brotliCompressSync, constants } = require("node:zlib");
            const wasm = process.argv[1];
            writeFileSync(wasm + ".br", brotliCompressSync(readFileSync(wasm), {
                params: { [constants.BROTLI_PARAM_QUALITY]: 9 },
            }));
        ' "$wasm"
    fi
    gzip -n -9 -f "$wasm"
done
cp crates/web/LICENSE-LUCIDE.txt crates/web/LICENSE-GPUI-KIT.txt crates/web/LICENSE-LOBE-ICONS.txt crates/web/LICENSE-NOTO-SANS.txt crates/web/LICENSE-TIKZ.txt "$out/"
cp crates/web/changes.css crates/web/panel.css crates/web/app.css crates/transcript/patch.css crates/web/start.js crates/web/callback.html crates/web/callback.js "$out/"
manifest=$(
    cd "$out"
    sha256sum start.js tikz-worker.js zentrale_web.js ./*.wasm.gz ./*.wasm.br ./*.css || exit 1
    if [ -d snippets ]; then
        find snippets -type f -print0 | LC_ALL=C sort -z | xargs -0 -r sha256sum
    fi
)
build=$(printf '%s\n' "$manifest" | sha256sum | cut -c 1-20)
printf '%s\n' "$build" > "$out/VERSION"
sed "s|/app/|/app/$build/|g" crates/web/index.html > "$out/index.html"
