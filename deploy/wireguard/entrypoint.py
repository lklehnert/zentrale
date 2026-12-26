"""Configure an optional chat-only WireGuard link, then start as Zentrale."""

import os
from pathlib import Path
import runpy
import stat
import subprocess
import sys

PROFILE = Path("/run/secrets/wg.conf")
CLEAN = {"PATH": "/usr/sbin:/usr/bin:/sbin:/bin"}


def configure(profile, run):
    info = profile.stat()
    if not stat.S_ISREG(info.st_mode) or info.st_uid != 0 or info.st_mode & 0o077:
        raise ValueError("the WireGuard profile must be readable by root only")
    if info.st_size > 16 * 1024:
        raise ValueError("the WireGuard profile exceeds the size limit")
    parse = runpy.run_path(Path(__file__).with_name("profile.py"))["parse_profile"]
    addresses, resolvers, mtu, peer = parse(profile.read_text())
    run("ip", "link", "add", "wg0", "type", "wireguard")
    run("wg", "setconf", "wg0", "/dev/stdin", data=peer)
    for address in addresses:
        run("ip", "address", "add", str(address), "dev", "wg0", "noprefixroute")
    run("ip", "link", "set", "wg0", "mtu", str(mtu), "up")
    for version in sorted({address.version for address in addresses}):
        family = f"-{version}"
        run("ip", family, "route", "add", "default", "dev", "wg0", "table", "51820")
        # Only sockets explicitly bound to wg0 use its route table.
        run("ip", family, "rule", "add", "pref", "95", "oif", "wg0", "lookup", "51820")
    return str(resolvers[0])


def command(*args, data=None):
    subprocess.run(args, input=data, text=True, env=CLEAN, check=True, timeout=10,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def main():
    os.umask(0o077)
    env = dict(os.environ, HOME="/data")
    if PROFILE.exists():
        if os.getuid() != 0:
            sys.exit("WireGuard setup needs a root entrypoint with NET_ADMIN.")
        try:
            env["ZENTRALE_VPN_DNS"] = configure(PROFILE, command)
        except (OSError, ValueError, KeyError, subprocess.SubprocessError):
            sys.exit("WireGuard setup failed. Check profile permissions and kernel support.")
    args = sys.argv[1:]
    if os.getuid() == 0:
        args = [
            "/usr/bin/setpriv", "--reuid=10001", "--regid=10001", "--keep-groups",
            "--bounding-set=-all", "--inh-caps=-all", "--ambient-caps=-all",
            "--no-new-privs", *args,
        ]
    os.execvpe(args[0], args, env)


if __name__ == "__main__":
    main()
