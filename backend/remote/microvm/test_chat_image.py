"""Run on the worker with ZENTRALE_TEST_VM=cpu or gpu to test the actual image."""
import gzip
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
        self.config = dict(imageRecipe="recipe")

    def path(self):
        return runner.chat_image_path(self.root, self.artifact, self.config)

    def test_identity_tracks_only_image_inputs(self):
        path = self.path()
        self.config.update(gpu=True, gpuDevices=["0000:01:00.0"])
        self.assertEqual(self.path(), path)
        for change in (lambda: self.artifact.update(sha256="b" * 64),
                       lambda: self.config.update(imageRecipe="v2"),
                       lambda: (self.root / "zentrale").write_bytes(b"new")):
            change()
            self.assertNotEqual(path, self.path())
            path = self.path()

    def bundled(self, arch):
        assets = self.root / "microvm"
        if not assets.exists():
            assets.mkdir()
            for source in chat.HERE.iterdir():
                if source.is_file():
                    (assets / source.name).symlink_to(source.resolve())
            if not (assets / "terminal.py").exists():
                (assets / "terminal.py").symlink_to(chat.HERE.parent / "scripts/terminal.py")
        with patch.object(chat, "HERE", assets), patch.object(chat.platform, "machine", return_value=arch):
            config = chat.configuration("cpu")
        self.assertEqual(config["chatArchitecture"], arch)
        bundle = self.root / "images" / arch
        bundle.mkdir(parents=True)
        (bundle / "zentrale").write_bytes(("worker-" + arch).encode())
        (bundle / "runtime").mkdir(parents=True)
        (bundle / "runtime/busybox").touch()
        (bundle / "kernel/boot").mkdir(parents=True)
        (bundle / "kernel/boot/vmlinuz-test").touch()
        release = dict(config["release"], kernel={"apk": {"arch": arch}, "version": "test"})
        (bundle / "release.json").write_text(json.dumps(release))
        image = runner.chat_image_path(bundle, release["fedora"], config)
        image.touch()
        os.utime(image, (1, 1))
        return config, image

    def test_both_bundled_cpu_images_are_available_offline_without_warmup(self):
        for arch in ("x86_64", "aarch64"):
            config, image = self.bundled(arch)
            self.assertTrue(config["release"]["alpine"]["repository"].endswith("/" + arch))
            with patch.object(runner, "resolve_alpine_release", side_effect=AssertionError), \
                 patch.object(runner, "provision_base", side_effect=AssertionError):
                runtime, disk, kernel = runner.ensure_ready(self.root, config, None)
            self.assertEqual(disk, image)
            self.assertEqual(runtime, image.parent / "runtime")
            self.assertEqual(kernel, image.parent / "kernel/boot/vmlinuz-test")
            self.assertFalse((self.root / "setup.lock").exists())

    def test_missing_bundle_never_downloads_a_replacement(self):
        config, image = self.bundled("x86_64")
        image.parent.parent.rename(self.root / "missing")
        with patch.object(runner, "resolve_alpine_release", side_effect=AssertionError), \
             self.assertRaisesRegex(RuntimeError, "missing MicroVM bundle"):
            runner.ensure_ready(self.root, config, None)

    def test_broken_or_stale_bundle_fails_instead_of_downloading(self):
        config, image = self.bundled("x86_64")
        (image.parent / "zentrale").write_bytes(b"other")
        with self.assertRaisesRegex(RuntimeError, "does not match"):
            runner.ensure_ready(self.root, config, None)
        image.unlink()
        with self.assertRaisesRegex(RuntimeError, "incomplete"):
            runner.ensure_ready(self.root, config, None)

    def test_preflight_executes_the_vm_hosts_native_worker(self):
        for arch in ("aarch64", "x86_64"):
            _, image = self.bundled(arch)
            with (
                patch.object(chat, "HERE", self.root / "microvm"),
                patch.object(chat.platform, "machine", return_value=arch),
                patch.object(chat.runner, "prerequisites"),
                patch.object(chat.os, "umask"),
                patch.object(chat.os, "nice", return_value=10),
                patch.object(chat.os, "execl", side_effect=SystemExit(0)) as launch,
                self.assertRaises(SystemExit),
            ):
                chat.serve("preflight", "a" * 64, "cpu")
            binary = image.parent / "zentrale"
            launch.assert_called_once_with(binary, str(binary), "-vm-worker-version")

    def test_mismatched_host_architecture_is_rejected_before_launch(self):
        config, _ = self.bundled("x86_64")
        with patch.object(runner.platform, "machine", return_value="aarch64"), \
             self.assertRaisesRegex(runner.UnavailableError, "architecture"):
            runner.prerequisites(config)

    def test_arm_kernel_and_virt_machine(self):
        raw = bytes(56) + b"ARM\x64" + bytes(8)
        payload = gzip.compress(raw)
        header = b"MZ\x00\x00zimg" + runner.struct.pack("<II", 64, len(payload)) + bytes(8) + b"gzip"
        path = self.root / "kernel"
        path.write_bytes(header.ljust(64, b"\x00") + payload)
        runner.unpack_arm_kernel(path)
        self.assertEqual(path.read_bytes(), raw)
        path.write_bytes(b"not a kernel")
        with self.assertRaisesRegex(RuntimeError, "ARM64"):
            runner.unpack_arm_kernel(path)
        with patch.object(runner, "supports_free_page_reporting", return_value=False), \
             patch.object(runner.shutil, "which", side_effect=lambda name, **_: "/bin/" + name):
            args = runner.virtme_arguments(self.root, path, self.root,
                                           dict(chatImage=True, chatArchitecture="aarch64"))
        self.assertEqual(args[args.index("--arch") + 1], "aarch64")
        self.assertIn("/bin/qemu-system-aarch64", args)
        self.assertNotIn("microvm", args)

    def test_guest_package_service_accepts_only_repository_package_names(self):
        self.assertTrue(packages.valid(["tree", "python3-devel", "gcc-c++"]))
        for name in ("--nogpgcheck", "https://example.test/a.rpm", "/tmp/a.rpm", "a.rpm", "tree\nvim"):
            self.assertFalse(packages.valid([name]))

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
        commands = [
            "test -z \"$VIRTUAL_ENV\" && test ! -e /opt/zentrale/venv && "
            "python3 -c 'import sys; assert sys.prefix == sys.base_prefix' && "
            "uv --offline venv .venv && .venv/bin/python -c 'import sys; assert sys.prefix != sys.base_prefix; print(\"venv OK\")'",
            "uv pip install --python .venv/bin/python colorama",
            ".venv/bin/python -c 'import colorama; print(\"import OK\")'",
            "dnf install dos2unix && dos2unix -V 2>&1",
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
        for expected in ("venv OK", "colorama", "import OK", "dos2unix "):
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
