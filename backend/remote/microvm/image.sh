#!/bin/sh
# Runs only in a clean Fedora builder VM. Nothing from a chat is attached.
set -eu
dnf5 -y --setopt=install_weak_deps=False install squashfs-tools gcc glibc-static gzip make tar xz
root=/var/tmp/agent
dnf5 -y --installroot="$root" --releasever=45 --use-host-config \
    --setopt=install_weak_deps=False --setopt=tsflags=nodocs \
    install fedora-release-container fedora-repos dnf5 bash coreutils-single curl-minimal ca-certificates \
    findutils ripgrep grep gawk sed diffutils patch tar gzip git-core openssh-clients python3 poppler-utils libgcc libstdc++
install -Dm755 /opt/worker/zentrale "$root/opt/zentrale/worker/zentrale"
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

# Build the shared environment with Fedora's existing Python and a pinned uv.
# Use Fedora's interpreter without seeding pip or keeping a package cache.
uv_version=0.14.0
uv_archive="$net_source/uv.tar.gz"
uv_platform=uv-x86_64-unknown-linux-gnu
curl --fail --silent --show-error --location --proto '=https' --max-time 120 \
    "https://github.com/astral-sh/uv/releases/download/$uv_version/$uv_platform.tar.gz" \
    -o "$uv_archive"
printf '%s  %s\n' 5ef099434875a9c9178db4c6d058b829f9b0619aaf9258ee38dec848acc216b9 "$uv_archive" | sha256sum -c
tar -xzf "$uv_archive" -C "$net_source" "$uv_platform/uv"
install -Dm755 "$net_source/$uv_platform/uv" "$root/usr/local/bin/uv"
uv_licenses="$root/usr/share/licenses/uv"
install -d "$uv_licenses"
for license in LICENSE-APACHE LICENSE-MIT; do
    curl --fail --silent --show-error --location --proto '=https' --max-time 30 \
        "https://raw.githubusercontent.com/astral-sh/uv/$uv_version/$license" \
        -o "$uv_licenses/$license"
done
(cd "$uv_licenses" && sha256sum -c <<'CHECKSUMS'
c71d239df91726fc519c6eb72d318ec65820627232b2f796219e87dcf35d0ab4  LICENSE-APACHE
1cc45f0d9906624c92d834f7890c75f1f6fc6e5216743a8a26cb089dd0ca72b3  LICENSE-MIT
CHECKSUMS
)
chroot "$root" /usr/local/bin/uv --no-config --no-python-downloads venv \
    --python /usr/bin/python3 /opt/zentrale/venv
if [ "$#" -gt 0 ]; then
    cp -L --remove-destination /etc/resolv.conf "$root/etc/resolv.conf"
    chroot "$root" /usr/local/bin/uv --no-config --no-python-downloads --no-cache pip install \
        --python /opt/zentrale/venv/bin/python --default-index https://pypi.org/simple \
        --link-mode=copy -- "$@"
    rm -f "$root/etc/resolv.conf"
fi
# The VM has one unprivileged user with a machine-specific UID. Directory
# permissions let uv add or replace packages in this VM's RAM overlay.
find "$root/opt/zentrale/venv" -type d -exec chmod a+w {} +
install -Dm755 /opt/worker/microvm/packages.py "$root/usr/local/bin/dnf"
ln -s dnf "$root/usr/local/bin/dnf5"

# Discard download caches and logs, while retaining the RPM database for installs.
mksquashfs "$root" /home/zentrale/project/agent.squashfs \
    -noappend -no-xattrs -comp xz -b 256K -processors 3 -no-progress \
    -wildcards -e 'var/cache/*' 'var/log/*' \
        'usr/share/locale' 'usr/share/i18n' 'usr/lib*/python*/__pycache__' \
        'usr/lib*/python*/*/__pycache__' 'etc/machine-id'
