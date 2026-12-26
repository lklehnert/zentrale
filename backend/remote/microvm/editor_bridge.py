"""A private Unix bridge to the editor's TCP socket inside a chat VM.

The guest opens a small pool of streams through the explicit QEMU forward.
A browser request takes one stream. No listener is exposed on the host network.
"""

import os
from pathlib import Path
import queue
import select
import socket
import subprocess
import sys
import tempfile
import threading
import time

READY = b"ZENTRALE_EDITOR_READY\n"
ADDRESS = ("10.0.2.100", 9842)
STREAMS = 16


def pipe(left, right):
    with left, right:
        sockets = (left, right)
        while True:
            readable, _, _ = select.select(sockets, [], [])
            for source in readable:
                data = source.recv(65536)
                if not data:
                    return
                destination = right if source is left else left
                destination.sendall(data)


def listen(path):
    listener = socket.socket(socket.AF_UNIX)
    try:
        listener.bind(str(path))
        listener.listen(STREAMS)
    except BaseException:
        listener.close()
        raise
    return listener


class Host:
    def __init__(self, path):
        self.path = Path(path)
        self.available = queue.Queue(STREAMS)
        self.guest = None
        self.browser = None

    def __enter__(self):
        self.path.mkdir(mode=0o700)
        try:
            self.guest = listen(self.path / "guest")
            self.browser = listen(self.path / "browser")
        except BaseException:
            self.__exit__()
            raise
        for connection, handler in ((self.guest, self.available.put_nowait),
                                    (self.browser, self.forward)):
            threading.Thread(target=self.accept, args=(connection, handler), daemon=True).start()
        return self

    def __exit__(self, *_):
        for listener in (self.guest, self.browser):
            if listener is not None:
                listener.close()
        for name in ("guest", "browser"):
            (self.path / name).unlink(missing_ok=True)
        self.path.rmdir()

    def accept(self, listener, handler):
        while True:
            try:
                connection, _ = listener.accept()
            except OSError:
                return
            try:
                handler(connection)
            except queue.Full:
                connection.close()

    def forward(self, browser):
        # Keep the number of short-lived host threads bounded even if a
        # browser disconnects while the guest is busy.
        try:
            guest = self.available.get(timeout=10)
        except queue.Empty:
            browser.close()
            return
        threading.Thread(target=self.transfer, args=(guest, browser), daemon=True).start()

    @staticmethod
    def transfer(guest, browser):
        with guest, browser:
            try:
                guest.sendall(b"1")
                pipe(guest, browser)
            except OSError:
                pass


def serve_streams(path, address=ADDRESS):
    def worker():
        while True:
            try:
                with socket.create_connection(address, timeout=5) as outside:
                    outside.settimeout(None)
                    if outside.recv(1) != b"1":
                        return
                    with socket.socket(socket.AF_UNIX) as editor:
                        editor.connect(str(path))
                        pipe(outside, editor)
            except OSError:
                return

    for _ in range(STREAMS):
        threading.Thread(target=worker, daemon=True).start()


def serve(prefix):
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="zentrale-code-") as directory:
        path = Path(directory) / "editor"
        process = subprocess.Popen(
            ["/opt/zentrale/editor/bin/code-server", "--start-server",
             "--server-base-path", prefix, "--socket-path", str(path),
             "--without-connection-token", "--accept-server-license-terms",
             "--disable-telemetry", "--server-data-dir", directory + "/data"],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
        )
        try:
            deadline = time.monotonic() + 90
            while not path.is_socket():
                if process.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError("VS Code did not become ready")
                time.sleep(0.05)
            serve_streams(path)
            os.write(1, READY)
            return process.wait()
        finally:
            if process.poll() is None:
                process.terminate()


if __name__ == "__main__":
    sys.exit(serve(sys.argv[1]))
