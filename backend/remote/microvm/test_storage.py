"""Only the chat's own work and scratch directories enter the guest."""
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from test_runner import runner
from test_kernel import guest


class StorageTests(unittest.TestCase):
    def test_worker_exports_only_current_chat_and_control(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            runtime = root / "runtime"
            runtime.mkdir()
            (runtime / "busybox").write_bytes(b"test")
            control = root / "control"
            execution = {
                "workspace": str(root / "workspace"),
                "temporaryDirectory": str(root / "temporary"),
                "storage": [{"hostPath": "/var/tmp/project-unrelated"}],
            }
            configuration = {
                key: "test" for key in ("guest", "streams", "terminal", "init")
            }
            runner.prepare_control(control, configuration, runtime, execution)
            self.assertEqual((control / "workspace").readlink(), root / "workspace")
            self.assertEqual((control / "temporary").readlink(), root / "temporary")
            self.assertFalse((control / "storage-0").exists())
            with patch.object(runner.shutil, "which", return_value="/usr/bin/qemu"):
                args = runner.virtme_arguments(
                    runtime, Path("/boot/kernel"), control, execution
                )
            self.assertEqual(
                [args[i + 1].split("=")[0] for i, arg in enumerate(args) if arg == "--rwdir"],
                ["/run/zentrale-workspace", "/run/zentrale-temporary", "/run/zentrale-control"],
            )

    def test_guest_ignores_old_project_mounts(self):
        cmdline = " ".join(
            [
                "virtme_initmount0=/run/zentrale-workspace",
                "virtme_initmount1=/run/zentrale-temporary",
                "virtme_initmount2=/run/zentrale-control",
                "virtme_initmount3=/run/zentrale-storage-0",
                "virtme_initmount4=/run/zentrale-kernel",
            ]
        )
        with (
            patch.object(guest, "mount") as mount,
            patch.object(guest.os, "makedirs"),
            patch.object(guest.Path, "read_text", return_value=cmdline),
        ):
            guest.initialize_filesystems()
        exports = {
            call.args[1]: call.args[3]
            for call in mount.call_args_list
            if call.args[2:3] == ("9p",)
        }
        self.assertEqual(
            set(exports),
            {"/run/zentrale-workspace", "/run/zentrale-temporary",
             "/run/zentrale-control", "/run/zentrale-kernel"},
        )
        self.assertTrue(exports["/run/zentrale-kernel"] & guest.READONLY)
        self.assertFalse(exports["/run/zentrale-workspace"] & guest.READONLY)


if __name__ == "__main__":
    unittest.main()
