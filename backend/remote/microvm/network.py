"""Protected guest egress. The host can only relay to an owned Unix socket."""

import ipaddress
import os
from pathlib import Path
import re
import socket
import stat
import subprocess
import sys
import threading
import time


def gateway(path, argument, local=False):
    listener = Path(path).lstat()
    if local:
        pattern = r"/dev/shm/zentrale-(vpn|tor)-[a-zA-Z0-9_-]{16,64}/socks"
        parent = Path(path).parent.lstat()
        if not re.fullmatch(pattern, path) or parent.st_uid != os.getuid() \
                or not stat.S_ISDIR(parent.st_mode) or stat.S_IMODE(parent.st_mode) != 0o700:
            raise ValueError("invalid local guest gateway")
    elif not re.fullmatch(r"/dev/shm/zentrale-net-[a-zA-Z0-9_-]{16,64}\.sock", path) \
            or stat.S_IMODE(listener.st_mode) != 0o600:
        raise ValueError("invalid guest gateway path")
    if listener.st_uid != os.getuid() or not stat.S_ISSOCK(listener.st_mode):
        raise ValueError("guest gateway is not a private Unix socket")
    mode, setting = argument.split(",", 1)
    if mode == "vpn":
        return {"mode": mode, "dns": str(ipaddress.ip_address(setting))}
    if mode == "tor" and re.fullmatch(r"[a-zA-Z0-9_-]{16,64}", setting):
        return {"mode": mode, "identity": setting, "dns": "198.18.0.2"}
    raise ValueError("invalid guest gateway mode")


def relay(path):
    # QEMU launches one relay per SOCKS stream. A shared file descriptor
    # would mix independent connections and break the protocol.
    with socket.socket(socket.AF_UNIX) as upstream:
        upstream.connect(path)

        def upload():
            try:
                while data := os.read(0, 65536):
                    upstream.sendall(data)
                upstream.shutdown(socket.SHUT_WR)
            except OSError:
                pass

        threading.Thread(target=upload, daemon=True).start()
        while data := upstream.recv(65536):
            while data:
                count = os.write(1, data)
                data = data[count:]


def connect_tunnel(configuration, root, busybox, load_module):
    load_module("tun")
    # SLIRP has an address for the relay only. No ordinary gateway is added.
    # Both address families route through the tunnel once it exists.
    settings = Path("/run/zentrale-tunnel.yml")
    socks = """
tunnel:
  name: tun0
  mtu: 1500
  ipv4: 198.18.0.1
  ipv6: 'fd98:18::1'
socks5:
  address: 10.0.2.100
  port: 1080
  udp: tcp
"""
    if configuration["mode"] == "tor":
        tag = configuration["identity"]
        if not re.fullmatch(r"[a-zA-Z0-9_-]{16,64}", tag):
            raise ValueError("invalid Tor isolation tag")
        socks += f"""
  username: '{tag}'
  password: 'tor'
mapdns:
  address: 198.18.0.2
  port: 53
  network: 198.19.0.0
  netmask: 255.255.0.0
  cache-size: 1024
"""
    socks += """
misc:
  log-file: null
  max-session-count: 96
"""
    settings.write_text(socks, encoding="ascii")
    settings.chmod(0o600)
    process = subprocess.Popen(
        [str(Path(root) / "opt/zentrale/worker/hev-socks5-tunnel"), str(settings)],
        env={"PATH": "/usr/sbin:/usr/bin:/sbin:/bin"},
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
    )
    deadline = time.monotonic() + 5
    while not Path("/sys/class/net/tun0").is_dir():
        if process.poll() is not None or time.monotonic() >= deadline:
            raise RuntimeError("Protected VM network did not start")
        time.sleep(0.02)
    for family in ("-4", "-6"):
        subprocess.run(
            [busybox, "ip", family, "route", "replace", "default", "dev", "tun0"],
            check=True,
        )


if __name__ == "__main__":
    relay(sys.argv[1])
