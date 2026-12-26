"""Run on the worker with ZENTRALE_TEST_VM=cpu or gpu to test the actual image."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import runner


class ChatImageTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        for binary in ("goose", "zentrale"):
            (self.root / binary).write_bytes(binary.encode())
        self.artifact = {"sha256": "a" * 64}
        self.config = dict(workerDirectory=str(self.root), buildImage="recipe",
                           release={"fedora": self.artifact})

    def path(self):
        return runner.chat_image_path(self.root, self.artifact, self.config)

    def test_identity_tracks_only_image_inputs(self):
        path = self.path()
        self.config.update(gpu=True, gpuDevices=["0000:01:00.0"])
        self.assertEqual(self.path(), path)
        for change in (lambda: self.artifact.update(sha256="b" * 64),
                       lambda: self.config.update(buildImage="v2"),
                       lambda: (self.root / "zentrale").write_bytes(b"new"),
                       lambda: (self.root / "goose").write_bytes(b"new")):
            change()
            self.assertNotEqual(path, self.path())
            path = self.path()

    def test_age_is_measured_from_build_even_if_used_or_refresh_fails(self):
        path = self.path()
        path.write_bytes(b"previous")
        now = 2_000_000_000
        with patch.object(runner.time, "time", return_value=now), patch.object(
            runner, "install_fedora", side_effect=RuntimeError("offline")
        ) as build:
            for age in (0, 14 * 86400 - 1, 14 * 86400, 14 * 86400 + 1, -1):
                os.utime(path, (now, now - age))
                if 0 <= age < 14 * 86400:
                    self.assertEqual(runner.provision_base(self.root, self.config, None, None), path)
                    build.assert_not_called()
                else:
                    with self.assertRaisesRegex(RuntimeError, "offline"):
                        runner.provision_base(self.root, self.config, None, None)
                    self.assertEqual(path.read_bytes(), b"previous")
            self.assertEqual(build.call_count, 3)

    def test_guest_disk_is_read_only_without_editor_or_default_nic(self):
        request = dict(chatImage=True, editorPort=12345)
        with patch.object(runner, "supports_free_page_reporting", return_value=False), \
             patch.object(runner, "qemu_binary", return_value="qemu"):
            args = runner.virtme_arguments(self.root, Path("/boot/kernel"), self.root, request)
        self.assertIn("format=raw,readonly=on", args[args.index("-drive") + 1])
        self.assertNotIn("--net", args)
        self.assertNotIn("-netdev", args)
        self.assertEqual(args[args.index("-nic") + 1], "none")

    def test_protected_guest_only_has_the_relay_nic(self):
        request = dict(
            chatImage=True, network=True, gateway={"mode": "tor"},
            gatewayProxy="/dev/shm/zentrale-net-fixture.sock",
            gatewayRelay="/opt/zentrale/worker/microvm/network.py",
        )
        with patch.object(runner, "supports_free_page_reporting", return_value=False), \
             patch.object(runner, "qemu_binary", return_value="qemu"):
            args = runner.virtme_arguments(self.root, Path("/boot/kernel"), self.root, request)
        self.assertNotIn("--net", args)
        self.assertEqual(args.count("-netdev"), 1)
        self.assertIn("restrict=on,ipv6=off,guestfwd=tcp:10.0.2.100:1080-cmd:",
                      args[args.index("-netdev") + 1])
        self.assertFalse(any("hostfwd=" in arg for arg in args))

    @unittest.skipUnless(os.environ.get("ZENTRALE_TEST_VM"), "needs a configured KVM worker")
    def test_prepared_disk_and_tools(self):
        mode = os.environ["ZENTRALE_TEST_VM"]
        command = [sys.executable, "-BsE", str(Path(__file__).with_name("chat.py"))]
        path = Path(subprocess.check_output([*command, "setup", mode], text=True).strip())
        prepared = path.stat()
        print(f"Prepared chat image: {prepared.st_size / 2**20:.2f} MiB", flush=True)
        self.assertLessEqual(prepared.st_size, 100 * 2**20)
        result = subprocess.check_output([*command, "check", os.urandom(32).hex(), mode],
                                         stdin=subprocess.DEVNULL)
        self.assertEqual(result, b"Goose and MCP ready\n")
        self.assertEqual(path.stat().st_ino, prepared.st_ino)
        self.assertEqual(path.stat().st_mtime_ns, prepared.st_mtime_ns)


if __name__ == "__main__":
    unittest.main()
