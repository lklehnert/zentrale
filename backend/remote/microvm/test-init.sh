#!/bin/sh
# PID 1 for the disposable CI guest. Only the test peer needs loopback.
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/tmp
mkdir -p /dev /proc /sys /tmp /run /home
mount -t devtmpfs devtmpfs /dev
exec </dev/console >/dev/console 2>&1
trap 'busybox reboot -f' EXIT
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mkdir -p /dev/pts
mount -t devpts devpts /dev/pts
chmod 1777 /tmp
ip link set lo up
export ZENTRALE_CODEX_INTEGRATION=1
for package in remote agent; do
    setpriv --reuid=10001 --regid=10001 --clear-groups --no-new-privs \
        "/tests/$package.test" -test.v -test.timeout=90s \
        -test.run='^Test(ShortChatShellIsolatesWorkspacesAndRestoresAttachments|SideExecutorMountsProjectReadOnly)$'
done
