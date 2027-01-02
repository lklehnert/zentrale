#!/bin/sh
# Build-time only. Shells and agents create their own environments in the guest.
set -eu
root=/var/tmp/agent

# Finish the image on the native builder, after the architecture-specific
# package installation. Only this step needs the current Rust executable.
pack() {
    install -Dm755 "$1" "$root/opt/zentrale/worker/zentrale"
    mksquashfs "$root" "$2" \
        -noappend -no-xattrs -comp zstd -Xcompression-level 15 -b 256K -processors 3 -no-progress \
        -wildcards -e 'var/cache/*' 'var/log/*' \
            'usr/share/locale' 'usr/share/i18n' 'usr/lib*/python*/__pycache__' \
            'usr/lib*/python*/*/__pycache__' 'etc/machine-id'
}

case "${1-}" in
    --pack) pack "$2" "$3"; exit ;;
    --prepare) test "$#" = 1 || exit 2 ;;
    *) exit 2 ;;
esac
dnf5 -y --setopt=install_weak_deps=False install gcc glibc-static gzip make tar xz
dnf5 -y --installroot="$root" --releasever=45 --use-host-config \
    --setopt=install_weak_deps=False --setopt=tsflags=nodocs \
    install fedora-release-container fedora-repos dnf5 bash coreutils-single curl-minimal ca-certificates \
    findutils ripgrep fd-find file tree grep gawk sed diffutils patch which procps-ng \
    tar gzip xz bzip2 zstd zip unzip jq sqlite poppler-utils qpdf \
    git-core openssh-clients python3 python-unversioned-command libgcc libstdc++
# Build the pinned source used by OpenWrt. Build tools stay in this Docker stage.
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

# Install Astral's pinned tools without creating a venv or touching PyPI.
uv_version=0.14.0
uv_archive="$net_source/uv.tar.gz"
case "$(uname -m)" in
    x86_64) uv_sha=5ef099434875a9c9178db4c6d058b829f9b0619aaf9258ee38dec848acc216b9 ;;
    aarch64) uv_sha=8c02faed8eca1fba99194a9ee56c4795ff78d894bb28559cc2898257d7a88fef ;;
    *) exit 1 ;;
esac
uv_platform=uv-$(uname -m)-unknown-linux-gnu
curl --fail --silent --show-error --location --proto '=https' --max-time 120 \
    "https://github.com/astral-sh/uv/releases/download/$uv_version/$uv_platform.tar.gz" \
    -o "$uv_archive"
printf '%s  %s\n' "$uv_sha" "$uv_archive" | sha256sum -c
tar -xzf "$uv_archive" -C "$net_source" "$uv_platform/uv" "$uv_platform/uvx"
for tool in uv uvx; do
    install -Dm755 "$net_source/$uv_platform/$tool" "$root/usr/local/bin/$tool"
done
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
install -Dm755 /opt/worker/microvm/packages.py "$root/usr/local/bin/dnf"
ln -s dnf "$root/usr/local/bin/dnf5"
