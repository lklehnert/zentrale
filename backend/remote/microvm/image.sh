#!/bin/sh
# Runs only in a clean Fedora builder VM. Nothing from a chat is attached.
set -eu
dnf5 -y --setopt=install_weak_deps=False install squashfs-tools
root=/var/tmp/agent
dnf5 -y --installroot="$root" --releasever=45 --use-host-config \
    --setopt=install_weak_deps=False --setopt=tsflags=nodocs \
    install fedora-release-container bash coreutils-single curl-minimal ca-certificates \
    findutils ripgrep grep gawk sed diffutils patch tar gzip git-core openssh-clients python3 libgcc
install -Dm755 /opt/worker/zentrale "$root/opt/zentrale/worker/zentrale"
install -Dm755 /opt/worker/goose "$root/opt/zentrale/worker/goose"
# The runtime has no package manager. Exclude its build metadata and caches.
mksquashfs "$root" /home/zentrale/project/agent.squashfs \
    -noappend -no-xattrs -comp xz -b 256K -processors 3 -no-progress \
    -wildcards -e 'var/cache/*' 'var/log/*' 'var/lib/dnf*' 'usr/lib/sysimage/rpm' \
        'usr/share/locale' 'usr/share/i18n' 'usr/lib*/python*/__pycache__' \
        'usr/lib*/python*/*/__pycache__' 'etc/machine-id'
