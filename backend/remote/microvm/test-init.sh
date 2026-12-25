#!/bin/sh
# PID 1 for the disposable CI guest. Only the test peer needs loopback.
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/tmp
mkdir -p /dev /proc /sys /tmp /run /home
if [ "$#" -eq 0 ]; then
    mount -t devtmpfs devtmpfs /dev
    exec </dev/console >/dev/console 2>&1
    # The kernel's initial rootfs cannot be pivoted by Bubblewrap.
    mkdir /guest
    mount -t tmpfs tmpfs /guest
    cp -a /init /bin /etc /lib /lib64 /sbin /usr /tests /guest/
    mkdir /guest/dev
    mount --move /dev /guest/dev
    exec busybox switch_root /guest /init test
fi
trap 'busybox reboot -f' EXIT
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mkdir -p /dev/pts
mount -t devpts devpts /dev/pts
chmod 1777 /tmp
ip link set lo up
export ZENTRALE_CODEX_INTEGRATION=1
failed=0
for package in remote agent; do
    setpriv --reuid=10001 --regid=10001 --clear-groups --no-new-privs \
        "/tests/$package.test" -test.v -test.timeout=90s \
        -test.run='^Test(ShortChatShellIsolatesWorkspacesAndRestoresAttachments|SideExecutorMountsProjectReadOnly)$' || failed=1
done
exit "$failed"
