#!/usr/bin/python3 -I
"""Install signed Fedora packages within the current chat VM."""

import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sys
import threading


SOCKET = "/run/zentrale-packages/install.sock"
LIMIT = 8192


def valid(names):
    return isinstance(names, list) and 1 <= len(names) <= 64 and all(
        isinstance(name, str) and not name.lower().endswith(".rpm")
        and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9+_.-]{0,127}", name)
        for name in names
    )


def serve(listener, command):
    while True:
        connection, _ = listener.accept()
        with connection:
            status = 1
            try:
                connection.settimeout(5)
                with connection.makefile("rb") as request:
                    line = request.readline(LIMIT + 1)
                if len(line) > LIMIT or not line.endswith(b"\n"):
                    raise ValueError("Invalid package request.")
                names = json.loads(line)
                if not valid(names):
                    raise ValueError("Supply Fedora package names.")
                connection.settimeout(None)
                process = subprocess.run(
                    [*command, *names], env={"HOME": "/root", "PATH": "/usr/sbin:/usr/bin:/sbin:/bin"},
                    stdin=subprocess.DEVNULL, stdout=connection, stderr=subprocess.STDOUT,
                    timeout=110,
                )
                status = process.returncode if 0 <= process.returncode < 256 else 1
            except (OSError, ValueError, subprocess.TimeoutExpired) as error:
                try:
                    connection.sendall((str(error) + "\n").encode())
                except OSError:
                    pass
            try:
                connection.sendall(bytes([status]))
            except OSError:
                pass


def start(root, busybox, uid, gid):
    path = Path(root, SOCKET.lstrip("/"))
    path.parent.mkdir(mode=0o755)
    listener = socket.socket(socket.AF_UNIX)
    listener.bind(str(path))
    path.chmod(0o600)
    os.chown(path, uid, gid)
    listener.listen(4)
    command = [
        busybox, "chroot", str(root), "/usr/bin/dnf5", "-y",
        "--setopt=gpgcheck=1", "--setopt=install_weak_deps=False", "--setopt=tsflags=nodocs",
        "install", "--",
    ]
    threading.Thread(target=serve, args=(listener, command), daemon=True).start()


def main(args):
    if args[:1] == ["install"]:
        names = [name for name in args[1:] if name not in ("-y", "--assumeyes")]
    elif args[:2] == ["-y", "install"]:
        names = args[2:]
    else:
        names = []
    if not valid(names):
        print("Usage: dnf install PACKAGE [PACKAGE ...]", file=sys.stderr)
        return 2
    try:
        with socket.socket(socket.AF_UNIX) as connection:
            connection.connect(SOCKET)
            connection.sendall(json.dumps(names).encode() + b"\n")
            tail = b""
            while chunk := connection.recv(65536):
                block = tail + chunk
                sys.stdout.buffer.write(block[:-1])
                sys.stdout.buffer.flush()
                tail = block[-1:]
            return tail[0] if tail else 1
    except OSError:
        print("Fedora package installation is unavailable in this VM.", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
