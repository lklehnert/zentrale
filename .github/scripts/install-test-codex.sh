#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
version=$(cat "$root/backend/codexproxy/version")
directory=$(mktemp -d "${RUNNER_TEMP:-/tmp}/zentrale-codex.XXXXXX")
case "$(uname -m)" in
    x86_64) arch=x64; target=x86_64 ;;
    aarch64) arch=arm64; target=aarch64 ;;
    *) printf 'Unsupported test architecture\n' >&2; exit 1 ;;
esac
archive="https://registry.npmjs.org/@openai/codex/-/codex-$version-linux-$arch.tgz"
bin="package/vendor/$target-unknown-linux-musl/bin"
python3 - "$archive" "$directory/codex.tgz" <<'PY'
import shutil
import sys
import urllib.request

with urllib.request.urlopen(sys.argv[1], timeout=30) as source, open(sys.argv[2], "wb") as target:
    shutil.copyfileobj(source, target)
PY
tar -xzf "$directory/codex.tgz" -C "$directory" --strip-components=4 \
    "$bin/codex" "$bin/codex-code-mode-host"
test "$("$directory/codex" --version)" = "codex-cli $version"
test -x "$directory/codex-code-mode-host"
printf 'ZENTRALE_CODEX_BINARY=%s/codex\nZENTRALE_CODEX_INTEGRATION=1\n' "$directory" >> "$GITHUB_ENV"
printf '%s\n' "$directory" >> "$GITHUB_PATH"
