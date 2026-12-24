#!/bin/sh
# Write the portable viewer template to stdout. Only the inert gzip data
# slot is replaced during export. The digest covers all executable JS.
set -eu
cd "$(dirname "$0")/../.."
target=wasm32-unknown-unknown
test "$(wasm-bindgen --version)" = "wasm-bindgen 0.2.130"
cargo build --locked --release --target "$target" -p zentrale-transcript --features offline >&2
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
wasm-bindgen --target no-modules --no-typescript --out-dir "$out" \
    "${CARGO_TARGET_DIR:-target}/$target/release/zentrale_transcript.wasm"
cat "$out/zentrale_transcript.js" crates/transcript/start.js > "$out/boot.js"
if grep -qi '</script' "$out/boot.js"; then exit 1; fi
digest=$(openssl dgst -sha256 -binary "$out/boot.js" | base64 -w0)
test -n "$digest"
cat <<EOF
<!doctype html>
<html lang="de"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'sha256-$digest' 'wasm-unsafe-eval'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'">
<title>Zentrale · HTML</title><style>
EOF
cat crates/transcript/print.css crates/transcript/patch.css
cat <<'EOF'
</style></head>
<body><header></header><main class="activity">Zentrale …</main>
<script id="transcript-data" type="application/gzip">__ZENTRALE_TRANSCRIPT_GZIP__</script>
EOF
printf '<script id="runtime" type="application/gzip">'
gzip -n -9c "$out/zentrale_transcript_bg.wasm" > "$out/runtime.gz"
base64 -w0 "$out/runtime.gz"
printf '</script><script>'
cat "$out/boot.js"
printf '</script></body></html>\n'
