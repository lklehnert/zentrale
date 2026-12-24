#!/bin/sh
# Used only by the disposable CI and image build environments.
set -eu
case "$(uname -m)" in
    x86_64) sha=9687f3bb551b9f66f37ed32a40d7913a00f7962db653054e56857bc306c3227f ;;
    aarch64) sha=99ffc93ce80081b91632e2b539b782821a8f3439ab0fddc645287462b2f55d3d ;;
    *) exit 1 ;;
esac
name=wasm-bindgen-0.2.130-$(uname -m)-unknown-linux-musl
archive=$(mktemp)
trap 'rm -f "$archive"' EXIT
curl -fsSL --retry 3 "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/0.2.130/$name.tar.gz" -o "$archive"
echo "$sha  $archive" | sha256sum --check
tar -xzf "$archive" -C /usr/local/bin --strip-components=1 "$name/wasm-bindgen"
rustup target add wasm32-unknown-unknown
