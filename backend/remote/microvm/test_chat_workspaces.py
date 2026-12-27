"""Check workspace ownership, persistence across leases and idle cleanup."""
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import chat


class ChatWorkspaces(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.scope = "a" * 64
        environment = patch.dict(os.environ, {"ZENTRALE_LOCAL_VM_ROOT": str(self.root)})
        environment.start()
        self.addCleanup(environment.stop)

    def test_workspace_lease_drops_vm_scratch_and_retains_files(self):
        workspaces, scratch = [], []

        def stage(_state, execution, _configuration, _kernel):
            work = Path(execution["workspace"])
            temporary = Path(execution["temporaryDirectory"])
            workspaces.append(work)
            scratch.append(temporary)
            self.assertFalse((temporary / "scratch").exists())
            (temporary / "scratch").touch()
            if len(workspaces) == 1:
                (work / "notes.txt").write_text("survives")
            else:
                self.assertEqual((work / "notes.txt").read_text(), "survives")
            return work

        mocks = (
            patch("chat.os.nice", return_value=10),
            patch("chat.configuration", return_value={}),
            patch("chat.runner.prerequisites"),
            patch("chat.runner.resolve_gpu_configuration", side_effect=lambda config: config),
            patch("chat.runner.stage", side_effect=stage),
            patch("chat.runner.run_invocation", return_value=0),
            patch("chat.runner.stop_session"),
        )
        with contextlib.ExitStack() as stack:
            for mock in mocks:
                stack.enter_context(mock)
            for _ in range(2):
                with patch.dict(os.environ):
                    self.assertEqual(chat.serve("serve", self.scope, "cpu"), 0)
        self.assertEqual(workspaces[0], workspaces[1])
        self.assertNotEqual(scratch[0], scratch[1])
        self.assertTrue(all(not path.exists() for path in scratch))
        self.assertGreater(self.storage("usage")["bytes"], 0)
        with socket.socket(socket.AF_UNIX) as lease:
            lease.bind(f"\0zentrale-{os.getuid()}-{self.scope}")
            with self.assertRaises(OSError):
                self.storage("clear")
            self.assertTrue(workspaces[0].is_dir())
        self.assertEqual(self.storage("clear"), {"bytes": 0, "exists": False})
        self.assertFalse(workspaces[0].exists())

    def test_only_the_validated_private_ram_directory_can_be_exported(self):
        ram = Path("/dev/shm") / f"zentrale-private-{self.scope}"
        execution = {
            "workspace": str(ram / "work"),
            "temporaryDirectory": str(ram / "temporary"),
        }
        with patch("chat.runner.cache_directory") as cache:
            with self.assertRaisesRegex(RuntimeError, "kernel or control filesystems"):
                chat.runner.validate_execution(execution)
            self.assertIs(chat.runner.validate_execution(execution, private_root=ram), cache.return_value)
            execution["workspace"] = str(ram.parent / "another-session")
            with self.assertRaisesRegex(RuntimeError, "kernel or control filesystems"):
                chat.runner.validate_execution(execution, private_root=ram)

    def test_measurement_distinguishes_empty_and_unavailable_workspaces(self):
        blank, unavailable = "b" * 64, "c" * 64
        path = chat.workspace(self.root, self.scope, create=True)
        (path / "file").write_bytes(b"fixture")
        (path.parent / unavailable).mkdir(mode=0o755)
        with contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(chat.sizes(",".join((self.scope, blank, unavailable))), 0)
        self.assertEqual(
            json.loads(output.getvalue()),
            {self.scope: self.storage("usage")["bytes"], blank: 0, unavailable: None},
        )

    def test_import_publishes_only_a_complete_copy_into_an_idle_empty_workspace(self):
        source = self.root / "previous"
        source.mkdir()
        (source / "notes.txt").write_bytes(b"fixture\0")
        (source / ".hidden").touch()
        (source / "reference").symlink_to("notes.txt")
        cache = self.root / "worker"
        cache.mkdir(mode=0o700)
        scope = hashlib.sha256(b"continued-chat").hexdigest()
        target = chat.workspace(cache, scope, create=True)
        with patch.dict(os.environ, {"ZENTRALE_LOCAL_VM_ROOT": str(cache)}):
            with socket.socket(socket.AF_UNIX) as lease:
                lease.bind(f"\0zentrale-{os.getuid()}-{scope}")
                with self.assertRaises(OSError):
                    chat.import_workspace("continued-chat", source)

            def partial_copy(args, **_):
                (args[-1] / "partial").touch()
                raise subprocess.CalledProcessError(1, args)

            with patch.object(chat.subprocess, "run", side_effect=partial_copy):
                with self.assertRaises(subprocess.CalledProcessError):
                    chat.import_workspace("continued-chat", source)
            self.assertEqual(list(target.iterdir()), [])
            self.assertEqual(list(target.parent.iterdir()), [target])

            chat.import_workspace("continued-chat", source)
            self.assertEqual((target / "notes.txt").read_bytes(), b"fixture\0")
            self.assertTrue((target / ".hidden").is_file())
            self.assertEqual((target / "reference").readlink(), Path("notes.txt"))
            self.assertEqual((source / "notes.txt").read_bytes(), b"fixture\0")
            with self.assertRaisesRegex(ValueError, "not empty"):
                chat.import_workspace("continued-chat", source)

    def storage(self, action):
        with contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(chat.serve(action, self.scope, "cpu"), 0)
        return json.loads(output.getvalue())
