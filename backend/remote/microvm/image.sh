#!/bin/sh
# Runs only in a clean Fedora builder VM. Nothing from a chat is attached.
set -eu
dnf5 -y --setopt=install_weak_deps=False install squashfs-tools gcc glibc-static make tar xz
root=/var/tmp/agent
dnf5 -y --installroot="$root" --releasever=45 --use-host-config \
    --setopt=install_weak_deps=False --setopt=tsflags=nodocs \
    install fedora-release-container bash coreutils-single curl-minimal ca-certificates \
    findutils ripgrep grep gawk sed diffutils patch tar gzip git-core openssh-clients python3 libgcc libstdc++
install -Dm755 /opt/worker/zentrale "$root/opt/zentrale/worker/zentrale"
install -Dm755 /opt/worker/goose "$root/opt/zentrale/worker/goose"
# Build the pinned source used by OpenWrt. Build tools stay in this builder VM.
net_source=$(mktemp -d)
trap 'rm -rf -- "$net_source"' EXIT
curl --fail --silent --show-error --location --proto '=https' --max-time 120 \
  https://github.com/heiher/hev-socks5-tunnel/releases/download/2.21.0/hev-socks5-tunnel-2.21.0.tar.xz \
  -o "$net_source/source.tar.xz"
printf '%s  %s\n' c44024187f71ddcda046e719aae4176db53838601c0b76e92457046ef56c59fc "$net_source/source.tar.xz" | sha256sum -c
tar -xJf "$net_source/source.tar.xz" -C "$net_source" --strip-components=1
make -s -j3 -C "$net_source" ENABLE_STATIC=1
install -Dm755 "$net_source/bin/hev-socks5-tunnel" "$root/opt/zentrale/worker/hev-socks5-tunnel"
install -Dm644 "$net_source/LICENSE" "$root/usr/share/licenses/hev-socks5-tunnel/License"

# The runtime has no package manager. Exclude its build metadata and caches.
mksquashfs "$root" /home/zentrale/project/agent.squashfs \
    -noappend -no-xattrs -comp xz -b 256K -processors 3 -no-progress \
    -wildcards -e 'var/cache/*' 'var/log/*' 'var/lib/dnf*' 'usr/lib/sysimage/rpm' \
        'usr/share/locale' 'usr/share/i18n' 'usr/lib*/python*/__pycache__' \
        'usr/lib*/python*/*/__pycache__' 'etc/machine-id'
