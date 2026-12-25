#!/bin/sh
# Build only the key utility. The SHA-256 digest is published in
# https://www.openssh.org/releasenotes.html
set -eu
dest=$(realpath -m "$1")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
curl --fail --silent --show-error --retry 3 --proto '=https' \
  https://cdn.openbsd.org/pub/OpenBSD/OpenSSH/portable/openssh-10.6p2.tar.gz -o release.tar.gz
echo '9ae44872090cf2f06b3cf9ff147e7f16f309671340763ed2f99248398ae29d5b  release.tar.gz' | sha256sum -c -
tar -xzf release.tar.gz
cd openssh-10.6p2
./configure --without-zlib
make -j4 ssh-keygen
install -s -m 0755 ssh-keygen "$dest"
install -m 0644 LICENCE "$dest.LICENCE"
