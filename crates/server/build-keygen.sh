#!/bin/sh
# Build the matched SSH client and key utility. The SHA-256 digest is published in
# https://www.openssh.org/releasenotes.html
set -eu
dest=$(realpath -m "$1")
test_dir=${2:-}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
curl --fail --silent --show-error --retry 3 --proto '=https' \
  https://cdn.openbsd.org/pub/OpenBSD/OpenSSH/portable/openssh-10.6p2.tar.gz -o release.tar.gz
echo '9ae44872090cf2f06b3cf9ff147e7f16f309671340763ed2f99248398ae29d5b  release.tar.gz' | sha256sum -c -
tar -xzf release.tar.gz
cd openssh-10.6p2
./configure --without-zlib
make -j4 ssh-keygen ssh
install -s -m 0755 ssh "$dest.client"
install -s -m 0755 ssh-keygen "$dest"
install -m 0644 LICENCE "$dest.LICENCE"

if [ -n "$test_dir" ]; then
    make -j4 sshd sshd-auth sshd-session ssh-agent ssh-add
    install -d -m 0755 "$test_dir"
    install -s -m 0755 ssh ssh-keygen sshd sshd-session sshd-auth ssh-agent ssh-add "$test_dir/"
fi
