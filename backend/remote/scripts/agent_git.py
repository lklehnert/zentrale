"""Run Git with a one-use SSH transport over the invocation's stdin/stdout."""

import json
import os
from pathlib import Path
import shlex
import subprocess
import sys


RELAY = r"""
import ipaddress
import os
import shlex
import struct
import sys
import threading

receive, send = map(int, sys.argv[1:3])
host, port, service, path = sys.argv[3:7]
arguments = sys.argv[7:]
if arguments[:2] == ["-o", "SendEnv=GIT_PROTOCOL"]:
    arguments = arguments[2:]
if arguments[:1] == ["-p"] and len(arguments) >= 2:
    if arguments[1] != port:
        sys.exit("Git rewrote the authorized SSH port")
    arguments = arguments[2:]
elif port != "22":
    sys.exit("Missing authorized SSH port")


def normalize_host(destination):
    user, separator, hostname = destination.partition("@")
    if ":" in hostname:
        hostname = str(ipaddress.IPv6Address(hostname.strip("[]")))
    return user + separator + hostname.lower()


if len(arguments) != 2 or normalize_host(arguments[0]) != host or shlex.split(arguments[1]) != [service, path]:
    sys.exit("Git rewrote the authorized SSH destination or service")


def write_all(fd, data):
    remaining = memoryview(data)
    while remaining:
        remaining = remaining[os.write(fd, remaining):]


def send_packets():
    # An empty record carries Git's stdin EOF independently of process exit.
    try:
        while chunk := os.read(0, 65536):
            write_all(send, struct.pack("!I", len(chunk)))
            write_all(send, chunk)
        write_all(send, b"\x00" * 4)
    except BrokenPipeError:
        pass


write_all(send, b"\x01")
sender = threading.Thread(target=send_packets, daemon=True)
sender.start()
try:
    while chunk := os.read(receive, 65536):
        write_all(1, chunk)
except BrokenPipeError:
    pass
finally:
    # Let Git observe remote EOF while its input copier sends the final record.
    os.close(1)
sender.join()
"""


def main():
    request = json.loads(sys.argv[1])
    workspace = Path.cwd().resolve()
    directory = (workspace / request["Directory"]).resolve(strict=True)
    if not directory.is_relative_to(workspace):
        sys.exit("Git directory must be inside the current project workspace")

    receive, send = os.dup(0), os.dup(1)
    environment = dict(
        os.environ,
        GIT_SSH_VARIANT="ssh",
        GIT_ALLOW_PROTOCOL="ssh",
        GIT_TERMINAL_PROMPT="0",
        GIT_SSH_COMMAND=shlex.join([
            sys.executable, "-I", "-c", RELAY, str(receive), str(send),
            request["Host"], request["Port"], request["Service"], request["Path"],
        ]),
    )
    return subprocess.run(
        ["git", "-c", "protocol.version=0", *request["Args"]],
        cwd=directory, env=environment,
        stdin=subprocess.DEVNULL, stdout=sys.stderr, pass_fds=(receive, send),
    ).returncode


if __name__ == "__main__":
    sys.exit(main())
