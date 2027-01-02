"""Exercise the real guest/host stream pumps without booting KVM or mounting."""

import errno
import hashlib
import importlib.util
import json
import os
import shutil
import socket
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest.mock import patch


DIRECTORY = Path(__file__).parent


def load(name, filename):
    spec = importlib.util.spec_from_file_location(name, DIRECTORY / filename)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


streams = load("mailbox_streams", "streams.py")
guest = load("stream_guest_init", "init.py")
runner = load("stream_host_runner", "runner.py")


class StreamingTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.control = Path(temporary.name)
        (self.control / "streams.py").write_bytes(
            (DIRECTORY / "streams.py").read_bytes()
        )
        self.job = self.control / "requests" / "job"
        self.job.mkdir(parents=True)

    def test_protocol_pipe_batches_attachment_frames_and_preserves_partial_tail(self):
        stream = streams.MailboxStream(self.job, "stdin")
        self.assertLessEqual(stream.CHUNK_BYTES * stream.QUEUED_CHUNKS, 2 * 1024 * 1024)
        self.assertEqual(streams.MailboxStream(self.job, "stdout").QUEUED_CHUNKS, 32)
        payload = bytes(range(256)) * 3200 + b"tail"
        parts = iter([payload[i:i + 8192] for i in range(0, len(payload), 8192)] + [b""])
        with patch.object(runner.os, "read", side_effect=lambda fd, size: next(parts)), \
             patch.object(runner.select, "select", return_value=([0], [], [])):
            runner.copy_protocol_input(stream)
        stream.close()
        self.assertEqual(stream.sequence, 3)
        receiver = streams.MailboxStream(self.job, "stdin")
        self.assertEqual(b"".join(iter(receiver.read, b"")), payload)

    def test_interactive_request_flushes_while_input_pipe_remains_open(self):
        source, sink = os.pipe()
        self.addCleanup(os.close, source)
        stream = streams.MailboxStream(self.job, "stdin")
        receiver = streams.MailboxStream(self.job, "stdin")
        thread = threading.Thread(target=runner.copy_protocol_input, args=(stream, source))
        thread.start()
        try:
            os.write(sink, b"request\n")
            deadline = time.monotonic() + 1
            while (chunk := receiver.read()) is None and time.monotonic() < deadline:
                time.sleep(0.001)
            self.assertEqual(chunk, b"request\n")
        finally:
            os.close(sink)
            thread.join(timeout=1)
        self.assertFalse(thread.is_alive())

    def test_terminal_uses_authenticated_socket_in_both_directions(self):
        (self.job / "request.json").write_text('{"terminalStream": true}')
        stream_file = self.control / "streams.py"
        stream_file.write_text(stream_file.read_text().replace('"10.0.2.2"', '"127.0.0.1"'))
        (self.control / "supervisor.pid").write_text(json.dumps(runner.process_reference()))
        input_read, input_write = os.pipe()
        self.addCleanup(os.close, input_read)
        self.addCleanup(os.close, input_write)
        payload = b"terminal input\x00\x1b"
        os.write(input_write, payload)
        results = {1: bytearray(), 2: bytearray()}
        failures = []
        original_read, original_popen = os.read, subprocess.Popen

        def run_guest():
            try:
                deadline = time.monotonic() + 5
                while not (self.job / "started").exists():
                    if time.monotonic() >= deadline:
                        raise TimeoutError("terminal stream was not started")
                    time.sleep(0.005)
                endpoint = json.loads((self.job / "terminal.json").read_text())
                # A loopback connection alone cannot impersonate the guest.
                with socket.create_connection(("127.0.0.1", endpoint["port"]), timeout=3) as impostor:
                    impostor.sendall(b"0" * 32)
                    if impostor.recv(1):
                        raise RuntimeError("unauthenticated peer received data")
                guest.run_job(self.job)
            except BaseException as error:
                failures.append(error)

        def fake_guest(_args, **kwargs):
            return original_popen(
                [sys.executable, "-c",
                 f"import sys; data=sys.stdin.buffer.read({len(payload)}); "
                 "sys.stdout.buffer.write(data); sys.stderr.write('diagnostic'); sys.exit(7)"],
                **kwargs,
            )

        def partial_write(descriptor, data):
            count = min(3, len(data))
            results[descriptor].extend(data[:count])
            return count

        with (
            patch.object(guest, "CONTROL", str(self.control)),
            patch.object(guest.subprocess, "Popen", side_effect=fake_guest),
            patch.object(runner.os, "read", side_effect=lambda fd, size: original_read(input_read if fd == 0 else fd, size)),
            patch.object(runner.os, "write", side_effect=partial_write),
        ):
            worker = threading.Thread(target=run_guest, daemon=True)
            worker.start()
            self.assertEqual(runner.run_invocation(self.job), 7)
            worker.join(timeout=3)
        self.assertFalse(worker.is_alive())
        self.assertEqual(failures, [])
        self.assertEqual(results[1], payload)
        self.assertEqual(results[2], b"diagnostic")
        self.assertEqual((self.job / "status").read_text(), "7")
        self.assertTrue((self.job / "acknowledged").exists())
        self.assertFalse(list(self.job.glob("*.chunk")))

    def test_acknowledged_job_is_retired_before_retryable_cleanup(self):
        retired = self.control / "retired"
        retired.mkdir()
        (self.job / "started").touch()
        (self.job / "acknowledged").touch()
        workers = {}

        with patch.object(guest.threading, "Thread") as worker:
            guest.dispatch_jobs(self.job.parent, workers)
            worker.assert_not_called()
        self.assertTrue((self.job / "reclaimable").exists())

        moved = retired / self.job.name
        with patch.object(runner.shutil, "rmtree", side_effect=OSError(errno.ENOTEMPTY, "late file")):
            runner.supervise_invocations(self.control)
        self.assertFalse(self.job.exists())
        with self.assertRaises(FileNotFoundError):
            (self.job / "cancel").touch()
        self.assertTrue(moved.is_dir())
        runner.supervise_invocations(self.control)
        self.assertFalse(moved.exists())

    def test_guest_preserves_large_regular_and_persistent_protocol_streams(self):
        for protocol in (False, True):
            with self.subTest(protocol=protocol):
                self.exercise_guest(protocol)

    def exercise_guest(self, protocol):
        job = self.job / str(protocol)
        job.mkdir()
        (job / "request.json").write_text(json.dumps({"protocolIO": protocol}))
        # Protocol crosses the former 16 MiB lifetime input limit; both cases
        # cross the former 4 MiB output limit. Real child pipes carry the bytes.
        block = bytes(range(256)) * 256
        count = 384 if protocol else 96
        expected = hashlib.sha256(block * count).hexdigest()
        script = (
            "import hashlib, sys\n"
            "digest = hashlib.sha256()\n"
            "while data := sys.stdin.buffer.read1(65536):\n"
            " digest.update(data)\n"
            " sys.stdout.buffer.write(data)\n"
            " sys.stdout.buffer.flush()\n"
            "sys.stderr.write(digest.hexdigest())\n"
        )
        original_popen = subprocess.Popen
        deadline = time.monotonic() + 10
        failures, results = [], {}

        def receive(name):
            try:
                stream = streams.MailboxStream(job, name)
                digest, received, text = hashlib.sha256(), 0, bytearray()
                while time.monotonic() < deadline:
                    data = stream.read()
                    if data is None:
                        time.sleep(0.001)
                        continue
                    if not data:
                        results[name] = (digest.hexdigest(), received, text)
                        return
                    digest.update(data)
                    received += len(data)
                    if name == "stderr":
                        text.extend(data)
                raise TimeoutError(name)
            except BaseException as error:
                failures.append(error)

        readers = [
            threading.Thread(target=receive, args=(name,))
            for name in ("stdout", "stderr")
        ]
        for reader in readers:
            reader.start()
        if not protocol:
            (job / "stdin").write_bytes(block * count)
            (job / "stdin.eof").touch()
        with (
            patch.object(guest, "CONTROL", str(self.control)),
            patch.object(
                guest.subprocess,
                "Popen",
                side_effect=lambda _args, **kwargs: original_popen(
                    [sys.executable, "-u", "-c", script], **kwargs
                ),
            ),
        ):
            worker = threading.Thread(target=guest.run_job, args=(job,))
            worker.start()
            if protocol:
                input_stream = streams.MailboxStream(
                    job, "stdin", lambda: time.monotonic() > deadline
                )
                for _ in range(count):
                    input_stream.write(block)
                input_stream.close()
            worker.join(timeout=10)
            self.assertFalse(worker.is_alive(), "guest stream did not finish")

        for reader in readers:
            reader.join(timeout=10)
            self.assertFalse(reader.is_alive())
        self.assertEqual(failures, [])
        self.assertEqual((job / "status").read_text(), "0")
        self.assertEqual(results["stdout"][:2], (expected, len(block) * count))
        self.assertEqual(results["stderr"][2].decode(), expected)
        self.assertEqual(list(job.glob("*.chunk")), [])

    def test_backpressure_bounds_storage_and_cancellation_unblocks_writer(self):
        cancelled = threading.Event()
        failures = []
        stream = streams.MailboxStream(self.job, "stdout", cancelled.is_set)

        def fill():
            try:
                stream.write(b"x" * 8 * 1024 * 1024)
            except InterruptedError as error:
                failures.append(error)

        writer = threading.Thread(target=fill)
        writer.start()
        deadline = time.monotonic() + 3
        while (
            len(list(self.job.glob("*.chunk"))) < stream.QUEUED_CHUNKS
            and time.monotonic() < deadline
        ):
            time.sleep(0.005)
        files = list(self.job.glob("*.chunk"))
        self.assertTrue(writer.is_alive(), "writer silently discarded excess bytes")
        self.assertEqual(len(files), stream.QUEUED_CHUNKS)
        self.assertLessEqual(
            sum(file.stat().st_size for file in files), 2 * 1024 * 1024
        )

        cancelled.set()
        writer.join(timeout=1)
        self.assertFalse(writer.is_alive())
        self.assertEqual(len(failures), 1)

    def test_host_forwards_large_output_even_when_ssh_writes_are_partial(self):
        (self.job / "request.json").write_text("{}")
        (self.control / "supervisor.pid").write_text(
            json.dumps(runner.process_reference())
        )
        block = b"startup\n" + bytes(range(256)) * 256 + b"\nfinal diagnostic\n"
        expected = hashlib.sha256(block * 100).hexdigest()
        digest, errors = hashlib.sha256(), []

        def produce():
            try:
                output = streams.MailboxStream(self.job, "stdout")
                for _ in range(100):
                    output.write(block)
                output.close()
                streams.MailboxStream(self.job, "stderr").close()
                guest.save_status(self.job, 0)
            except BaseException as error:
                errors.append(error)

        def partial_write(descriptor, data):
            accepted = min(10007, len(data))
            if descriptor == 1:
                digest.update(data[:accepted])
            return accepted

        writer = threading.Thread(target=produce)
        writer.start()
        original_read = os.read
        with (
            patch.object(
                runner.os,
                "read",
                side_effect=lambda fd, size: (
                    b"" if fd == 0 else original_read(fd, size)
                ),
            ),
            patch.object(runner.os, "write", side_effect=partial_write),
        ):
            self.assertEqual(runner.run_invocation(self.job), 0)
        writer.join(timeout=3)
        self.assertFalse(writer.is_alive())
        self.assertEqual(errors, [])
        self.assertEqual(digest.hexdigest(), expected)
        self.assertTrue((self.job / "acknowledged").exists())

    def test_host_reports_failure_before_guest_streams_start(self):
        (self.job / "request.json").write_text("{}")
        (self.job / "status").write_text("125")
        (self.job / "stderr").write_text("MicroVM task failed: missing guest runtime")
        diagnostic = bytearray()

        def write(descriptor, data):
            if descriptor == 2:
                diagnostic.extend(data)
            return len(data)

        original_read = os.read
        with (
            patch.object(
                runner.os,
                "read",
                side_effect=lambda fd, size: (
                    b"" if fd == 0 else original_read(fd, size)
                ),
            ),
            patch.object(runner.os, "write", side_effect=write),
        ):
            self.assertEqual(runner.run_invocation(self.job), 125)
            # The input pump can finish after the status has been returned.
            # Let it publish EOF before restoring stdin and removing the mailbox.
            deadline = time.monotonic() + 3
            while not (self.job / "stdin.eof").exists():
                if time.monotonic() >= deadline:
                    self.fail("stdin pump did not finish")
                time.sleep(0.001)
        self.assertIn(b"missing guest runtime", diagnostic)

    def test_old_client_exits_when_recovery_replaces_its_supervisor(self):
        (self.job / "request.json").write_text("{}")
        reference = runner.process_reference()
        (self.control / "supervisor.pid").write_text(json.dumps(reference))
        original_read = os.read
        original_sleep = time.sleep

        def recovered(_duration):
            # This test replaces an idle supervisor, not an active stdin pump.
            # Wait for its real EOF marker before removing the mailbox; otherwise
            # the input thread can create stdin.eof during shutil.rmtree.
            deadline = time.monotonic() + 2

            while not (self.job / "stdin.eof").exists():
                if time.monotonic() >= deadline:
                    self.fail("stdin pump did not finish before simulated recovery")

                original_sleep(0.001)

            shutil.rmtree(self.job)
            (self.control / "supervisor.pid").write_text(
                json.dumps(dict(reference, started="replacement"))
            )

        with (
            patch.object(runner.time, "sleep", side_effect=recovered),
            patch.object(
                runner.os,
                "read",
                side_effect=lambda fd, size: (
                    b"" if fd == 0 else original_read(fd, size)
                ),
            ),
        ):
            with self.assertRaises(runner.InvocationInterrupted) as failure:
                runner.run_invocation(self.job)
            self.assertEqual(failure.exception.reason, "generation_replaced")


if __name__ == "__main__":
    unittest.main()
