#!/bin/sh
# Install the static Linux CLI from the same upstream release on both architectures.
set -eu
dest=$(realpath -m "$1")
version=1.64.0
case "$(uname -m)" in
  aarch64|arm64) arch=aarch64; digest=be89e888a0bdf0ec098246b33a3ba35acc5dc96b09b78f109340d1f1796e0775 ;;
  x86_64|amd64) arch=x86_64; digest=b5e60faa5ba4a90d146ecd2dd49d10a4d87155a0ef87bf12e0069ddae095e5f2 ;;
  *) echo 'Unsupported Goose architecture' >&2; exit 1 ;;
esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
fetch() {
  curl -fsSL --retry 3 --proto '=https' "$1" -o "$2"
  echo "$3  $2" | sha256sum -c -
}
fetch "https://github.com/aaif-goose/goose/releases/download/v$version/goose-$arch-unknown-linux-musl.tar.gz" goose.tar.gz "$digest"
fetch "https://raw.githubusercontent.com/aaif-goose/goose/v$version/LICENSE" LICENSE 44459b86c2e96fdbfd8a6b5c33d30d4b04b5293fcb2ec96fe4dcc4e0f90b8962
tar -xzf goose.tar.gz ./goose
test "$(HOME="$work" ./goose --version | tr -d '[:space:]')" = "$version"
install -D -m 0755 goose "$dest"
install -m 0644 LICENSE "$dest.LICENSE"
