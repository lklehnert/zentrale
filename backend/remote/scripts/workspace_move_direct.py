"""One-use, encrypted archive stream between already authorized SSH hosts."""

import hmac
import json
import signal
import socket
import ssl
import struct
import subprocess
import sys
import tempfile
import time
from pathlib import Path

CHUNK = 256 * 1024


class ArchiveError(Exception):
    pass


def read_secret(peer, size):
    value = bytearray()
    while len(value) < size:
        chunk = peer.recv(size - len(value))
        if not chunk:
            raise ConnectionError("direct handshake closed")
        value.extend(chunk)
    return value


def archive_transfer(peer, settings):
    # Bound inactivity, not the duration of a healthy transfer.
    peer.settimeout(120)
    sending = settings["mode"] == "send"
    with tempfile.TemporaryFile(dir="/tmp") as script:
        script.write(settings["command"].encode())
        script.seek(0)
        fd = script.fileno()
        child = subprocess.Popen(
            ["/bin/sh", f"/proc/self/fd/{fd}"], pass_fds=(fd,),
            stdin=subprocess.DEVNULL if sending else subprocess.PIPE,
            stdout=subprocess.PIPE if sending else subprocess.DEVNULL,
        )
    try:
        if sending:
            while chunk := child.stdout.read(CHUNK):
                peer.sendall(struct.pack("!I", len(chunk)) + chunk)
        else:
            with peer.makefile("rb") as stream:
                while True:
                    header = stream.read(4)
                    if len(header) != 4:
                        raise ConnectionError("direct archive ended without a completion frame")
                    size = struct.unpack("!I", header)[0]
                    if size == 0:
                        break
                    if size > CHUNK:
                        raise ConnectionError("invalid direct archive frame")
                    block = stream.read(size)
                    if len(block) != size:
                        raise ConnectionError("incomplete direct archive frame")
                    try:
                        child.stdin.write(block)
                    except BrokenPipeError as exc:
                        raise ArchiveError("archive receiver closed its input") from exc
            try:
                child.stdin.close()
            except BrokenPipeError as exc:
                raise ArchiveError("archive receiver closed its input") from exc
        status = child.wait()
        if status:
            raise ArchiveError(f"archive process exited with status {status}")
        if sending:
            peer.sendall(struct.pack("!I", 0))
    finally:
        if child.poll() is None:
            child.kill()
            child.wait()
        for stream in (child.stdin, child.stdout):
            if stream is not None:
                try:
                    stream.close()
                except BrokenPipeError:
                    pass


def listener_context(settings):
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    with tempfile.TemporaryDirectory(prefix="zentrale-move-tls-") as directory:
        certificate = Path(directory) / "certificate"
        private_key = Path(directory) / "private-key"
        certificate.write_text(settings["certificate"])
        private_key.write_text(settings["privateKey"])
        context.load_cert_chain(certificate, private_key)
    return context


def connect_listener():
    if socket.has_dualstack_ipv6():
        try:
            return socket.create_server(("", 0), family=socket.AF_INET6, dualstack_ipv6=True)
        except OSError:
            pass
    return socket.create_server(("", 0))


def listen(settings, secret):
    context = listener_context(settings)
    with connect_listener() as listener:
        deadline = time.monotonic() + 10
        print(listener.getsockname()[1])
        while time.monotonic() < deadline:
            listener.settimeout(max(0.01, deadline - time.monotonic()))
            connection, _ = listener.accept()
            with connection:
                connection.settimeout(2)
                try:
                    peer = context.wrap_socket(connection, server_side=True)
                except OSError:
                    continue
                with peer:
                    try:
                        if not hmac.compare_digest(read_secret(peer, len(secret)), secret):
                            continue
                        peer.sendall(b"\x01")
                    except OSError:
                        continue
                    listener.close()
                    archive_transfer(peer, settings)
                    return
        raise TimeoutError("no authenticated direct transfer peer")


def dial(settings, secret):
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    # The certificate is unique to this transfer. SSH delivers it to this
    # process, so DNS and the remote port do not establish trust.
    context.check_hostname = False
    context.load_verify_locations(cadata=settings["certificate"])
    with socket.create_connection((settings["host"], settings["port"]), timeout=4) as connection:
        with context.wrap_socket(connection) as peer:
            peer.sendall(secret)
            if read_secret(peer, 1) != b"\x01":
                raise ConnectionError("direct transfer authentication was rejected")
            print("ready")
            archive_transfer(peer, settings)


def cancel(*_):
    raise SystemExit(143)


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, cancel)
    settings = json.load(sys.stdin)
    secret = bytes.fromhex(settings["secret"])
    try:
        if "privateKey" in settings:
            listen(settings, secret)
        else:
            dial(settings, secret)
    except ArchiveError as failure:
        print(failure, file=sys.stderr)
        sys.exit(76)
    except OSError as failure:
        print(failure, file=sys.stderr)
        sys.exit(75)
