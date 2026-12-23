"""Start the single-container runtime. Only the routing helper keeps NET_ADMIN."""

import ctypes
import gzip
import os
from pathlib import Path
import shutil
import signal
import socket
import stat
import subprocess
import sys
import time


WORKER_ROOT = Path('/opt/zentrale/worker')
DIRECT_ROOT = Path('/opt/zentrale/direct')
STATE = Path('/data/zentrale.sqlite.codex')
ARCHIVES = Path('/opt/zentrale')
BACKUP = Path('/run/zentrale-resolv.original')
CLEAN = {'PATH': '/usr/sbin:/usr/bin:/sbin:/bin'}
LIBC = ctypes.CDLL(None, use_errno=True)


def checked(result):
    if result < 0:
        err = ctypes.get_errno()
        raise OSError(err, os.strerror(err))


def jail(root, uid, program, env):
    # Do this before exec, leaving no shell, namespace handles, supplementary
    # groups, capabilities or way to regain privileges in either filesystem.
    checked(LIBC.prctl(38, 1, 0, 0, 0))  # PR_SET_NO_NEW_PRIVS
    for cap in range(int(Path('/proc/sys/kernel/cap_last_cap').read_text()) + 1):
        checked(LIBC.prctl(24, cap, 0, 0, 0))  # PR_CAPBSET_DROP
    os.chroot(root)
    os.chdir('/')
    os.setgroups([])
    os.setgid(10001)
    os.setuid(uid)
    os.execve(program[0], program, env)


def worker():
    checked(LIBC.unshare(0x00020000 | 0x40000000))  # CLONE_NEWNS | CLONE_NEWNET
    root = WORKER_ROOT

    def mount(*args):
        subprocess.run(['mount', '-n', *args], check=True)

    mount('--make-rprivate', '/')
    subprocess.run(['ip', 'link', 'set', 'lo', 'up'], check=True)
    mount('-t', 'proc', '-o', 'ro,nosuid,nodev,noexec', 'proc', root / 'proc')
    mount('-t', 'tmpfs', '-o', 'nosuid,nodev,noexec,mode=1777,size=1g', 'tmpfs', root / 'tmp')
    # On amd64 the exact same archive also goes to guest VMs. The executable
    # copies exist only in this namespace and cannot be changed by the worker.
    binaries = root / 'usr/local/bin'
    mount('-t', 'tmpfs', '-o', 'nosuid,nodev,mode=0755,size=512m', 'tmpfs', binaries)
    for name in ('codex', 'codex-code-mode-host'):
        with gzip.open(ARCHIVES / (name + '.gz')) as archive, (binaries / name).open('xb') as binary:
            shutil.copyfileobj(archive, binary, 1024 * 1024)
        (binaries / name).chmod(0o555)
    mount('-o', 'remount,bind,ro,nosuid,nodev', binaries)
    for path in (str(STATE), '/private-ipc', '/dev/null', '/dev/zero', '/dev/urandom', '/dev/random'):
        mount('--bind', path, root / path[1:])
    swap = Path('/sys/fs/cgroup/memory.swap.max')
    if swap.is_file():
        target = root / str(swap)[1:]
        mount('--bind', swap, target)
        mount('-o', 'remount,bind,ro', target)
    jail(root, 10001, ['/tini', '--', '/codex-worker'], {
        'PATH': '/usr/local/bin', 'ZENTRALE_CODEX_SOCKET': str(STATE / '.worker.sock')})


def direct():
    # A private copy keeps LAN DNS independent of live VPN DNS changes.
    for name in ('hosts', 'resolv.conf'):
        source = BACKUP if name == 'resolv.conf' and BACKUP.exists() else Path('/etc') / name
        target = DIRECT_ROOT / 'etc' / name
        target.write_bytes(source.read_bytes())
        target.chmod(0o644)
    jail(DIRECT_ROOT, 10002, ['/share-dialer'], {})


def wait_ready(child, path):
    deadline = time.monotonic() + 45
    while child.poll() is None and time.monotonic() < deadline:
        with socket.socket(socket.AF_UNIX) as probe:
            probe.settimeout(1)
            if probe.connect_ex(str(path)) == 0:
                return
        time.sleep(0.05)
    sys.exit(f'Isolated process failed to start at {path}')


def launch():
    # Create state as the service account, never follow a volume symlink as root.
    if not stat.S_ISDIR(STATE.parent.lstat().st_mode):
        sys.exit('Invalid data volume')
    drop = ['setpriv', '--reuid=10001', '--regid=10001', '--bounding-set=-all', '--no-new-privs']
    subprocess.run([*drop, '--clear-groups', 'mkdir', '-p', '-m', '0700', STATE], env=CLEAN, check=True)
    if not stat.S_ISDIR(STATE.lstat().st_mode) or STATE.stat().st_uid != 10001:
        sys.exit('Invalid Codex state directory')
    script = ['/usr/bin/python3', '-I', __file__]
    # Create a nested PID namespace for the worker and its private procfs.
    # The parent stays in Docker's PID namespace, including for later children.
    original = os.open('/proc/self/ns/pid', os.O_RDONLY)
    checked(LIBC.unshare(0x20000000))  # CLONE_NEWPID
    codex = subprocess.Popen([*script, 'worker'], env=CLEAN)
    checked(LIBC.setns(original, 0))
    os.close(original)
    worker_socket = str(STATE / '.worker.sock')
    wait_ready(codex, worker_socket)
    dialer = subprocess.Popen([*script, 'direct'], env=CLEAN)
    share_socket = str(DIRECT_ROOT / 'run/share-dialer/direct.sock')
    wait_ready(dialer, share_socket)
    env = dict(os.environ, HOME='/data', ZENTRALE_CODEX_SOCKET=worker_socket, ZENTRALE_SHARE_SOCKET=share_socket)
    env.pop('ZENTRALE_VPN_LEGACY', None)
    env.pop('ZENTRALE_VPN_FD', None)
    web, helper = socket.socketpair()
    routing = subprocess.Popen(['setpriv', '--bounding-set=-all,+net_admin', '--clear-groups',
                                '--no-new-privs', '/usr/bin/python3', '-I', '/opt/zentrale/wireguard.py',
                                '--control', str(helper.fileno())], env=CLEAN, pass_fds=(helper.fileno(),))
    helper.close()
    env['ZENTRALE_VPN_FD'] = str(web.fileno())
    if Path('/run/secrets/wg.conf').exists():
        env['ZENTRALE_VPN_LEGACY'] = '1'
    server = subprocess.Popen([*drop, '--keep-groups', '/usr/local/bin/zentrale', *sys.argv[1:]],
                              env=env, pass_fds=(web.fileno(),))
    web.close()
    # Re-exec with no secrets or privileges. This process is PID 1 and reaps
    # orphaned descendants. Exiting tears down the entire container namespace.
    os.execvpe('setpriv', [*drop, '--clear-groups', *script, 'monitor',
                           *map(str, (server.pid, codex.pid, dialer.pid, routing.pid))], CLEAN)


def monitor(server, codex, dialer, routing):
    def stop(*_):
        try:
            os.kill(server, signal.SIGTERM)
        except ProcessLookupError:
            pass

    for sig in (signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, stop)
    failed = False
    while True:
        pid, status = os.wait()
        if pid == server:
            sys.exit(1 if failed else os.waitstatus_to_exitcode(status))
        if pid in (codex, dialer, routing):
            # The control socket is normally closed just before the server exits.
            if pid == routing and status == 0:
                continue
            failed = True
            stop()


if __name__ == '__main__':
    os.umask(0o077)
    if sys.argv[1:] == ['worker']:
        worker()
    elif sys.argv[1:] == ['direct']:
        direct()
    elif sys.argv[1:2] == ['monitor']:
        monitor(*map(int, sys.argv[2:]))
    else:
        launch()
