"""Run on the worker with ZENTRALE_TEST_VM=cpu or gpu to test the actual image."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import chat
import packages
import runner


class ChatImageTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        (self.root / "zentrale").write_bytes(b"worker")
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
                       lambda: (self.root / "zentrale").write_bytes(b"new")):
            change()
            self.assertNotEqual(path, self.path())
            path = self.path()

    def test_python_package_settings_change_the_image_identity(self):
        repository = Path(chat.__file__).parent
        assets = self.root / "microvm"
        assets.mkdir()
        for name in ("init", "guest", "network", "streams", "terminal", "vfio", "nvidia", "packages"):
            (assets / (name + ".py")).touch()
        (assets / "image.sh").write_bytes((repository / "image.sh").read_bytes())
        (assets / "release.json").write_text("{}")
        with patch.object(chat, "HERE", assets):
            default, _ = chat.python_options([])
            custom, rest = chat.python_options(["--python-packages=XlsxWriter,ET_XMLFILE,xlsxwriter", "gateway"])
            empty, _ = chat.python_options(["--python-packages="])
            self.assertEqual(default, ("openpyxl",))
            self.assertEqual(custom, ("et-xmlfile", "xlsxwriter"))
            self.assertEqual(rest, ["gateway"])
            self.config.update(buildImage=chat.configuration("cpu", default)["buildImage"])
            baseline = self.path()
            self.config.update(buildImage=chat.configuration("cpu", custom)["buildImage"])
            self.assertIn("set -- et-xmlfile xlsxwriter\n", self.config["buildImage"])
            self.assertNotEqual(baseline, self.path())
            self.config.update(buildImage=chat.configuration("cpu", empty)["buildImage"])
            self.assertNotEqual(baseline, self.path())
            with self.assertRaises(ValueError):
                chat.python_options(["--python-packages=--index-url"])

    def test_guest_package_service_accepts_only_repository_package_names(self):
        self.assertTrue(packages.valid(["tree", "python3-devel", "gcc-c++"]))
        for name in ("--nogpgcheck", "https://example.test/a.rpm", "/tmp/a.rpm", "a.rpm", "tree\nvim"):
            self.assertFalse(packages.valid([name]))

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

    def test_guest_disk_is_read_only_without_a_default_nic(self):
        request = dict(chatImage=True)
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
        self.assertEqual(result, b"Zentrale MicroVM worker v2\n")
        self.assertEqual(path.stat().st_ino, prepared.st_ino)
        self.assertEqual(path.stat().st_mtime_ns, prepared.st_mtime_ns)
        code = (
            "from io import BytesIO; from openpyxl import Workbook, load_workbook; "
            "f = BytesIO(); book = Workbook(); book.active['A1'] = 42; book.save(f); "
            "assert load_workbook(f).active['A1'].value == 42; print('XLSX OK')"
        )
        commands = [
            "python3 -c \"" + code + "\"",
            "uv pip install --no-cache colorama && python -c 'import colorama; print(colorama.__version__)'",
            "dnf install tree && tree --version",
        ]
        operations = [
            json.dumps({"name": "run_shell", "arguments": json.dumps({"command": text})})
            for text in commands
        ]
        operations.append(json.dumps({"name": "run_shell", "arguments": json.dumps({"commands": [
            "for _ in $(seq 1 50); do test -f .batch-ready && break; sleep .1; done; test -f .batch-ready && printf first",
            "touch .batch-ready; printf second; exit 4",
        ]})}))
        reply = subprocess.check_output(
            [*command, "serve", os.urandom(32).hex(), mode],
            input=('{"shell_batches":true}\n' + "\n".join(operations) + "\n").encode(),
            timeout=300,
        )
        ack = b"zentrale-vm-v2\nzentrale-vm-b2\n"
        self.assertTrue(reply.startswith(ack))
        rest = reply[len(ack):]
        for expected in ("XLSX OK", "colorama", "tree v"):
            end = 4 + int.from_bytes(rest[:4], "big")
            result = json.loads(rest[4:end])
            self.assertEqual(result["exitCode"], 0, result)
            self.assertIn(expected, result["output"])
            rest = rest[end:]
        end = 4 + int.from_bytes(rest[:4], "big")
        batch = json.loads(rest[4:end])["results"]
        self.assertEqual([(item["output"], item["exitCode"]) for item in batch],
                         [("first", 0), ("second", 4)])
        self.assertFalse(rest[end:])


if __name__ == "__main__":
    unittest.main()
