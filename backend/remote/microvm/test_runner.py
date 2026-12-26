"""Local checks for host-side trust boundaries; actual KVM is tested over SSH."""

import errno
import hashlib
import importlib.util
import io
import json
import os
import subprocess
from pathlib import Path
import stat
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import zipfile
from contextlib import redirect_stderr


DIRECTORY = Path(__file__).parent
specification = importlib.util.spec_from_file_location(
    "microvm_runner", DIRECTORY / "runner.py"
)
runner = importlib.util.module_from_spec(specification)
specification.loader.exec_module(runner)


class MicroVMRunnerTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.cache = runner.private_directory(self.root / "cache")

    def test_private_runtime_does_not_offload_to_disk(self):
        root = self.root / "session"
        with patch.dict(os.environ, {"ZENTRALE_LOCAL_VM_ROOT": str(root),
                                     "ZENTRALE_PRIVATE_BASE_CACHE": str(self.cache)}):
            self.assertEqual(runner.runtime_caches(), (root / "runtime",))
            self.assertEqual(runner.disk_cache_directory(), root / "disks")
            scope = root / "runtime" / "scopes" / "guest"
            self.assertEqual(runner.session_scope(scope, create=True), scope)
            self.assertTrue(runner.offloaded_disk(scope).is_relative_to(root))
            self.assertFalse(any(self.cache.iterdir()))

    def test_pool_runner_and_children_keep_lower_priority(self):
        inherited = os.getpriority(os.PRIO_PROCESS, 0)
        for pool, initial in ((False, inherited), (True, inherited), (True, max(inherited, 15))):
            with self.subTest(pool=pool, initial=initial):
                child = os.fork()
                if child == 0:
                    try:
                        os.setpriority(os.PRIO_PROCESS, 0, initial)
                        with (patch.object(runner.sys, "argv", ["runner", "ensure", json.dumps({"pool": pool})]),
                              patch.object(runner, "resolve_gpu_configuration"),
                              patch.object(runner, "prerequisites"), patch.object(runner.sys, "stdout", io.StringIO())):
                            self.assertEqual(runner.main(), 0)
                        expected = max(initial, 10) if pool else initial
                        self.assertEqual(os.getpriority(os.PRIO_PROCESS, 0), expected)
                        self.assertEqual(int(subprocess.check_output(["nice"])), expected)
                        os._exit(0)
                    except BaseException:
                        os._exit(1)
                self.assertEqual(os.waitpid(child, 0)[1], 0)

    def test_pool_cpu_limit_uses_stricter_host_or_site_limit(self):
        pool = {"pool": True, "vmCpuMinutes": 90}
        with patch.object(runner.resource, "getrlimit", return_value=(3600, 7200)):
            self.assertIsNone(runner.pool_cpu_limit({}))
            self.assertEqual(runner.pool_cpu_limit(pool), 3600)
            self.assertEqual(runner.pool_cpu_limit({**pool, "vmCpuMinutes": 20}), 1200)
        unlimited = runner.resource.RLIM_INFINITY
        with patch.object(runner.resource, "getrlimit", return_value=(unlimited, unlimited)):
            self.assertIsNone(runner.pool_cpu_limit({"pool": True}))
            self.assertEqual(runner.pool_cpu_limit(pool), 5400)

    def test_qemu_cpu_accounting_checks_group_and_includes_system_threads(self):
        (self.root / "qemu.pid").touch()
        self.assertFalse(runner.QemuCPUTime(self.root, 101, {"cpuLimitSeconds": 60}).exhausted())
        (self.root / "qemu.pid").write_text("321")
        original = Path.read_text
        fields = ["S", "101", "101"] + ["0"] * 50
        def read_text(path):
            if str(path) == "/proc/321/stat":
                return "321 (qemu ) guest) " + " ".join(fields)
            return original(path)
        with patch.object(Path, "read_text", read_text), patch.object(runner.time, "monotonic") as clock:
            request = {"cpuLimitSeconds": 86400, "vcpus": 8}
            cpu = runner.QemuCPUTime(self.root, 101, request)
            clock.return_value = 1000000
            fields[11] = str(86300 * cpu.ticks)
            fields[40] = str(80000 * cpu.ticks)  # guest time already included
            self.assertFalse(cpu.exhausted())
            fields[12] = str(11 * cpu.ticks)
            clock.return_value += 1
            self.assertTrue(cpu.exhausted())
            self.assertFalse(runner.QemuCPUTime(self.root, 999, request).exhausted())
            self.assertFalse(runner.QemuCPUTime(self.root, 101, {}).exhausted())

    def test_cpu_limit_stops_vm_and_refuses_automatic_recovery(self):
        control = self.root / "session"
        control.mkdir()
        (control / "request.json").write_text('{"cpuLimitSeconds":60}')
        (control / "ready.json").touch()
        disk = self.root / "root.qcow2"
        disk.write_text("retained")
        # The real supervisor closes inherited descriptors. Run it in its own
        # process with a fake QEMU launcher and exercise the shutdown path.
        child = os.fork()
        if child == 0:
            try:
                with (patch.object(runner, "launch_vm", return_value=123),
                      patch.object(runner.os, "waitpid", return_value=(0, 0)),
                      patch.object(runner.QemuCPUTime, "exhausted", return_value=True),
                      patch.object(runner, "terminate_vm") as terminate):
                    runner.supervise(None, None, control)
                    terminate.assert_called_once_with(123, control)
                os._exit(0)
            except BaseException:
                os._exit(1)
        self.assertEqual(os.waitpid(child, 0)[1], 0)
        self.assertTrue((control / "stopped").is_file())
        self.assertEqual(json.loads((control / "failure.json").read_text())["reason"], "cpu_limit")
        with (patch.object(runner, "session_scope", return_value=self.root),
              patch.object(runner, "boot_session") as boot, self.assertRaises(runner.CPUTimeLimit)):
            runner.ensure_session(self.root, {"runnerHash": "test"}, None, {})
        boot.assert_not_called()
        self.assertEqual(disk.read_text(), "retained")

    def test_daemon_lease_uses_observed_contact_and_monotonic_time(self):
        path = self.root / "lease"
        path.touch()
        with patch.object(runner.time, "monotonic", return_value=100) as clock:
            lease = runner.DaemonLease(path)
            self.assertTrue(lease.active())
            clock.return_value = 1000
            self.assertFalse(lease.active())
            os.utime(path, ns=(1, 1))  # Contact remains valid after clock rollback.
            self.assertTrue(lease.active())
            clock.return_value = 1900
            self.assertFalse(lease.active())
            path.unlink()
            self.assertFalse(lease.active())

    def test_missing_guest_kernel_support_stops_before_boot_without_downgrade(self):
        result = subprocess.CompletedProcess([], 1, "", "modprobe: Module 9p not found")
        with (
            patch.object(runner.shutil, "which", return_value="/usr/sbin/modprobe"),
            patch.object(runner.subprocess, "run", return_value=result) as probe,
        ):
            with self.assertRaisesRegex(
                RuntimeError, "required kernel support is missing: 9p"
            ) as failure:
                runner.check_guest_kernel_modules()
            self.assertNotIsInstance(failure.exception, runner.UnavailableError)
            arguments = probe.call_args.args[0]
            self.assertIn("--dry-run", arguments)
            self.assertIn("--show-depends", arguments)
            self.assertEqual(arguments[arguments.index("--config") + 1], "/dev/null")

    def test_builtin_and_installed_guest_modules_are_supported(self):
        result = subprocess.CompletedProcess([], 0, "builtin virtio_console\n", "")
        with (
            patch.object(runner.shutil, "which", return_value="/usr/sbin/modprobe"),
            patch.object(runner.subprocess, "run", return_value=result),
        ):
            runner.check_guest_kernel_modules()

    def test_qemu_must_advertise_free_page_reporting(self):
        qemu = "/usr/bin/qemu-system-x86_64"
        for status, output, supported in (
            (0, "  free-page-reporting=<bool>\n", True),
            (0, "  free-page-hint=<bool>\n", False),
            (1, "  free-page-reporting=<bool>\n", False),
        ):
            with (
                self.subTest(status=status, output=output),
                patch.object(
                    runner.subprocess,
                    "run",
                    return_value=subprocess.CompletedProcess([], status, output, ""),
                ),
            ):
                self.assertEqual(runner.supports_free_page_reporting(qemu), supported)
        with patch.object(
            runner.subprocess, "run", side_effect=subprocess.TimeoutExpired(qemu, 5)
        ):
            self.assertFalse(runner.supports_free_page_reporting(qemu))

    def test_free_page_reporting_excludes_provisioning_and_vfio(self):
        balloon = "virtio-balloon-device,free-page-reporting=on"
        for request, supported, enabled in (
            ({}, True, True),
            ({}, False, False),
            ({"provision": True}, True, False),
            ({"gpuDevices": ["0000:65:00.0"]}, True, False),
            ({"gpuBackend": "nvidia", "gpuRuntime": "/runtime"}, True, True),
            ({"gpuBackend": "nvidia", "gpuRuntime": "/runtime"}, False, False),
        ):
            with (
                self.subTest(request=request, supported=supported),
                patch.object(
                    runner.shutil, "which", return_value="/usr/bin/qemu-system-x86_64"
                ),
                patch.object(
                    runner, "supports_free_page_reporting", return_value=supported
                ),
            ):
                arguments = runner.virtme_arguments(
                    self.cache, Path("/boot/kernel"), self.root, request
                )
                self.assertEqual(balloon in arguments, enabled)
                self.assertEqual("page_reporting.page_reporting_order=2" in arguments, enabled)
                self.assertEqual(arguments[arguments.index("--memory") + 1], "4096M")

    def test_hotplug_boots_with_base_ram_and_unplugged_capacity(self):
        request = {
            "memoryMode": "hotplug",
            "memoryMiB": 16384,
            "memorySocket": "/tmp/qmp.sock",
            "chatImage": True,
            "network": True,
            "gateway": {"mode": "vpn"},
            "gatewayProxy": "/dev/shm/zentrale-test.sock",
            "gatewayRelay": "/opt/zentrale/worker/microvm/network.py",
        }
        with (
            patch.object(runner, "qemu_binary", return_value="/usr/bin/qemu-system-x86_64"),
            patch.object(runner, "supports_free_page_reporting", return_value=True),
        ):
            arguments = runner.virtme_arguments(self.cache, Path("/boot/kernel"), self.root, request)
        self.assertEqual(arguments[arguments.index("--arch") + 1], "x86_64")
        self.assertEqual(arguments[arguments.index("--memory") + 1], "4096M,slots=1,maxmem=16384")
        self.assertIn("memory-backend-ram,id=zentrale-ram,size=12288M", arguments)
        self.assertIn(
            "virtio-mem-pci,id=zentrale-mem,memdev=zentrale-ram,block-size=2M,"
            "dynamic-memslots=on,unplugged-inaccessible=on,requested-size=0",
            arguments,
        )
        self.assertIn("memhp_default_state=online_movable", arguments)
        self.assertIn("virtio-blk-pci,drive=fedora", arguments)
        self.assertIn("virtio-net-pci,netdev=zentrale", arguments)

    def test_nested_amd_starts_hotplug_with_compatible_cpu_count_and_can_fallback(self):
        with (
            patch.object(runner, "memory_budget", return_value=(16 * 1024 * runner.MIB, 0)),
            patch.object(runner, "supports_free_page_reporting", return_value=True),
            patch.object(runner, "supports_hotplug_memory", return_value=True),
            patch.object(runner, "nested_amd_kvm", return_value=True),
            patch.object(
                runner, "launch_session",
                side_effect=[runner.StartupFailure("hotplug_unavailable", "missing driver"), self.root],
            ) as launch,
        ):
            self.assertEqual(runner.boot_session(None, {}, None, None, None, {}, "", 16), self.root)
        self.assertEqual([call.args[7:9] for call in launch.call_args_list], [(2, "hotplug"), (16, "balloon")])

    def test_early_boot_budget_only_applies_before_guest_init(self):
        control = self.cache
        self.assertIsNone(runner.boot_timeout(control, runner.KERNEL_BOOT_TIMEOUT))
        elapsed = runner.KERNEL_BOOT_TIMEOUT + 1
        self.assertEqual(runner.boot_timeout(control, elapsed)["reason"], "kernel_boot_timeout")
        (control / "startup-phase").write_text("vm_installing_packages")
        self.assertIsNone(runner.boot_timeout(control, elapsed))
        self.assertEqual(
            runner.boot_timeout(control, runner.STARTUP_TIMEOUT + 1)["reason"],
            "startup_timeout",
        )
        (control / "ready.json").touch()
        self.assertIsNone(runner.boot_timeout(control, runner.STARTUP_TIMEOUT + 1))

    def test_early_kernel_timeout_retries_once_and_reuses_successful_cpu_budget(self):
        scope = self.cache / "projects" / "first"
        other = self.cache / "projects" / "second"
        scope.mkdir(parents=True)
        other.mkdir()
        execution = {"temporaryDirectory": str(self.root / "scratch")}
        configuration = {"runnerHash": "fixture"}
        failure = runner.StartupFailure("kernel_boot_timeout", "kernel stalled")
        with (
            patch.object(runner, "available_vcpus", return_value=16),
            patch.object(runner, "ensure_ready", return_value=(None, None, Path("/boot/guest"))),
            patch.object(runner, "prepare_scope_disk", return_value=self.cache / "disk"),
            patch.object(
                runner, "boot_session", side_effect=[failure, scope / "session", other / "session"]
            ) as boot,
        ):
            self.assertEqual(runner.ensure_session(scope, configuration, None, execution), scope / "session")
            self.assertEqual(runner.ensure_session(other, configuration, None, execution), other / "session")
        self.assertEqual([call.args[-1] for call in boot.call_args_list], [16, 2, 2])

    def test_late_package_failure_does_not_trigger_cpu_retry(self):
        scope = self.cache / "projects" / "project"
        scope.mkdir(parents=True)
        with (
            patch.object(runner, "available_vcpus", return_value=16),
            patch.object(runner, "ensure_ready", return_value=(None, None, Path("/boot/guest"))),
            patch.object(runner, "prepare_scope_disk", return_value=self.cache / "disk"),
            patch.object(
                runner, "boot_session",
                side_effect=runner.StartupFailure("package_install_failed", "repository unavailable"),
            ) as boot,
        ):
            with self.assertRaises(runner.StartupFailure):
                runner.ensure_session(
                    scope, {"runnerHash": "fixture"}, None,
                    {"temporaryDirectory": str(self.root / "scratch")},
                )
        boot.assert_called_once()

    def test_bootstrap_failure_retains_a_bounded_diagnostic_after_cleanup(self):
        control = self.root / "bootstrap"
        control.mkdir()
        boot = control / "boot.log"
        boot.write_bytes(b"x" * 20000 + b"\nKernel panic: fs-9p unavailable\n\xff")
        error = runner.bootstrap_failure(
            self.cache, control, "Fedora initialization failed", 255
        )
        boot.unlink()
        diagnostic = json.loads(
            (self.cache / "fedora-bootstrap-failure.json").read_text()
        )
        self.assertEqual(diagnostic["exit"], 255)
        self.assertIn("Kernel panic: fs-9p unavailable", diagnostic["log"])
        self.assertLessEqual(len(diagnostic["log"]), 10000)
        self.assertIn("exit 255", str(error))

    def test_runtime_failure_survives_replacing_the_session(self):
        control = self.root / "session"
        control.mkdir()
        (control / "ready.json").touch()
        (control / "boot.log").write_text("x" * 20000 + "runtime failure details")
        runner.record_session_failure(control, {"error": "MicroVM stopped unexpectedly", "exit": 125})
        runner.stop_session(self.root)
        diagnostic = json.loads((self.root / "runtime-failure.json").read_text())
        self.assertFalse(control.exists())
        self.assertEqual(diagnostic["exit"], 125)
        self.assertLessEqual(len(diagnostic["output"]), 10000)
        self.assertTrue(diagnostic["output"].endswith("runtime failure details"))

    def test_fedora_bootstrap_stages_archive_inside_the_9p_export(self):
        digest = "a" * 64
        archive = self.cache / ("fedora-" + digest + ".tar.gz")
        archive.write_bytes(b"verified Fedora root filesystem")
        runtime = self.cache / "runtime"
        runtime.mkdir()
        (runtime / "busybox").touch()
        configuration = {
            "release": {"fedora": {"sha256": digest}},
            "guest": "",
            "streams": "",
            "terminal": "",
            "init": "",
        }

        def create_disk(arguments, **_):
            disk = Path(arguments[-2])
            staged_archive = disk.with_name("rootfs.tar.gz")
            # 9p mounts the control directory into the guest. A symlink to
            # an absolute host path would point outside the guest export.
            self.assertFalse(staged_archive.is_symlink())
            self.assertTrue(staged_archive.samefile(archive))
            disk.touch()

        def boot(_runtime, _kernel, control):
            # Timeout cleanup targets the bootstrap child's process group.
            self.assertEqual(os.getpgrp(), os.getpid())
            (control / "provisioned").touch()

        with (
            patch.object(runner.shutil, "which", return_value="/usr/bin/qemu-img"),
            patch.object(runner.subprocess, "run", side_effect=create_disk),
            patch.object(runner, "execute_vm", side_effect=boot),
        ):
            base = runner.provision_base(self.cache, configuration, runtime, None)
        self.assertEqual(base, self.cache / ("fedora-" + digest + ".raw"))
        self.assertTrue(base.is_file())
        self.assertTrue(archive.is_file())
        self.assertFalse(list(self.cache.glob("fedora-build-*")))

    def test_shared_cache_cannot_be_exported_by_another_project(self):
        with (
            patch.dict(os.environ, {"ZENTRALE_LOCAL_VM_ROOT": ""}),
            patch.object(runner, "private_directory", side_effect=lambda path: path),
            patch.object(runner, "offload_available") as offload,
        ):
            regular_cache, offloaded_cache = runner.runtime_caches()
            for use_offload, selected_cache in [(False, regular_cache), (True, offloaded_cache)]:
                with self.subTest(use_offload=use_offload):
                    offload.return_value = use_offload
                    self.assertEqual(
                        runner.cache_directory([Path("/home/example/project")]), selected_cache
                    )
                    for workspace in [Path("/"), Path("/tmp"), regular_cache, offloaded_cache]:
                        with self.subTest(workspace=workspace), self.assertRaises(RuntimeError):
                            runner.cache_directory([workspace])
                    with self.assertRaisesRegex(RuntimeError, "protected MicroVM disk cache"):
                        runner.cache_directory([Path("/var/tmp")])
                    with self.assertRaisesRegex(RuntimeError, "protected daemon runtime storage"):
                        runner.cache_directory(
                            [Path("/var/tmp") / ("zentrale-daemon-data-" + str(os.getuid()))]
                        )

    def test_offload_keeps_original_until_conversion_succeeds(self):
        scope = runner.private_directory(self.cache / "projects" / "project")
        disk = scope / "root.qcow2"
        disk.write_bytes(b"guest data")
        external = self.root / "disks" / "project.qcow2"

        def convert(command, *, destination):
            self.assertEqual(command[1:7], ["convert", "-q", "-f", "qcow2", "-O", "qcow2"])
            self.assertEqual(Path(command[-2]).read_bytes(), b"guest data")
            destination.write_bytes(b"converted guest data")

        with (
            patch.object(runner, "offloaded_disk", return_value=external),
            patch.object(runner, "offload_available", return_value=True) as offload,
            patch.object(runner.shutil, "which", return_value="/usr/bin/qemu-img"),
            patch.object(runner, "run_storage_command", side_effect=OSError("disk quota")) as image,
        ):
            with self.assertRaisesRegex(OSError, "disk quota"):
                runner.prepare_scope_disk(scope, None)
            self.assertEqual(disk.read_bytes(), b"guest data")
            self.assertFalse(external.exists())
            image.side_effect = convert
            self.assertEqual(runner.prepare_scope_disk(scope, None), external)
            self.assertFalse(disk.exists())
            self.assertEqual(external.read_bytes(), b"converted guest data")
            offload.return_value = False
            self.assertEqual(runner.prepare_scope_disk(scope, None), external)
            self.assertEqual(image.call_count, 2)

    def test_legacy_scope_preserves_lock_and_switches_control_after_cold_start(self):
        disk_cache = self.root / "disk-runtime"
        execution = {
            "agentId": "project-example", "projectId": "example",
            "installationId": "b" * 32,
            "workspace": str(self.root / "project"),
            "temporaryDirectory": str(self.root / "scratch"),
        }
        with (
            patch.object(runner, "runtime_caches", return_value=(self.cache, disk_cache)),
            patch.object(runner, "offload_available", return_value=True),
            patch.object(runner, "offload_project_scratch") as offload,
            patch.object(runner, "ensure_ready", return_value=("runtime", "base", "kernel")) as setup,
            patch.object(runner, "prepare_scope_disk", return_value="retained-disk") as disk,
            patch.object(runner, "boot_session") as boot,
        ):
            scope = runner.scope_directory(self.cache, execution)
            old_control = scope / "session"
            old_control.mkdir()
            self.assertEqual(runner.scope_directory(runner.cache_directory(), execution), scope)
            self.assertEqual(runner.session_scope(scope, create=True), scope)

            runner.ensure_session(scope, {"runnerHash": "test"}, None, execution)
            disk_scope = disk_cache / "projects" / scope.name
            self.assertFalse(old_control.exists())
            self.assertEqual(runner.session_scope(scope), disk_scope)
            self.assertEqual((disk_scope / "identity.json").read_bytes(),
                             (scope / "identity.json").read_bytes())
            offload.assert_called_once_with(Path(execution["temporaryDirectory"]))
            self.assertEqual(setup.call_args.args[0], disk_cache)
            disk.assert_called_once_with(scope, "base")
            self.assertEqual(boot.call_args.args[0], disk_scope)

            new_control = disk_scope / "session"
            new_control.mkdir()
            runner.stop_session(scope)
            self.assertFalse(new_control.exists())
            self.assertEqual(runner.scope_directory(disk_cache, execution), scope)

    def test_full_legacy_control_requests_recovery_only_without_a_running_invocation(self):
        scope = self.cache / "projects" / ("a" * 64)
        control = scope / "session"
        control.mkdir(parents=True)
        capacity = OSError(errno.ENOSPC, "No space left on device", str(control))
        with (
            patch.object(runner, "runtime_caches", return_value=(self.cache, self.root / "disk-runtime")),
            patch.object(runner, "offload_available", return_value=True),
            patch.object(runner, "supervisor_running", return_value=True),
            patch.object(runner, "guest_responding", side_effect=capacity),
            patch.object(runner, "active_invocations", return_value=True) as active,
            patch.object(runner, "stop_session") as stop,
        ):
            with self.assertRaises(OSError) as busy:
                runner.ensure_session(scope, {"runnerHash": "test"}, None, {})
            self.assertIs(busy.exception, capacity)
            active.return_value = False
            with self.assertRaises(runner.RecoveryRequired) as idle:
                runner.ensure_session(scope, {"runnerHash": "test"}, None, {})
            self.assertEqual(idle.exception.reason, "storage_full")
            stop.assert_not_called()

    def test_cold_boot_failure_keeps_disk_and_diagnostics_for_retry(self):
        scope = self.root / "scope"
        control = scope / "session"
        control.mkdir(parents=True)
        disk = scope / "root.qcow2"
        disk.write_bytes(b"existing guest files")
        (control / "boot.log").write_text("x" * 20000 + "\nInstalling 129/130\n")
        # The supervisor's generic exit must not hide PID 1's specific cause.
        (control / "failure.json").write_text(
            '{"error":"MicroVM stopped unexpectedly"}'
        )
        (control / "startup-failure.json").write_text(
            '{"reason":"package_install_timeout"}'
        )
        failure = runner.startup_failure(scope, control)
        self.assertIsInstance(failure, runner.StartupFailure)
        self.assertEqual(failure.reason, "package_install_timeout")
        runner.stop_session(scope)
        self.assertFalse(control.exists())
        self.assertEqual(disk.read_bytes(), b"existing guest files")
        diagnostic = json.loads((scope / "startup-failure.json").read_text())
        self.assertLessEqual(len(diagnostic["output"]), 10000)
        self.assertIn("Installing 129/130", diagnostic["output"])

    def test_unknown_boot_errors_do_not_become_retryable(self):
        control = self.root / "session"
        control.mkdir()
        (control / "boot.log").write_text("invalid guest configuration")
        (control / "startup-failure.json").write_text('{"reason":"unknown"}')
        self.assertNotIsInstance(
            runner.startup_failure(self.root, control), runner.StartupFailure
        )

    def test_cache_rejects_symlinks_and_shared_directory_permissions(self):
        link = self.root / "link"
        link.symlink_to(self.cache, target_is_directory=True)
        with self.assertRaises(RuntimeError):
            runner.private_directory(link)
        self.cache.chmod(0o755)
        with self.assertRaises(RuntimeError):
            runner.private_directory(self.cache)

    def test_download_is_bounded_and_checked_before_extraction(self):
        data = b"untrusted executable"
        with patch.object(
            runner.urllib.request, "urlopen", return_value=io.BytesIO(data)
        ):
            with self.assertRaisesRegex(RuntimeError, "SHA-256"):
                runner.download(
                    {"url": "https://example.test/runtime", "sha256": "0" * 64}
                )
        with patch.object(runner, "MAX_DOWNLOAD_BYTES", 8):
            with patch.object(
                runner.urllib.request, "urlopen", return_value=io.BytesIO(data)
            ):
                with self.assertRaises(RuntimeError):
                    runner.download(
                        {
                            "url": "https://example.test/runtime",
                            "sha256": hashlib.sha256(data).hexdigest(),
                        }
                    )

    def test_wheel_cannot_write_outside_installation_or_create_symlinks(self):
        for name, mode in [
            ("../../escaped", stat.S_IFREG | 0o700),
            ("link", stat.S_IFLNK | 0o700),
        ]:
            archive = io.BytesIO()
            with zipfile.ZipFile(archive, "w") as wheel:
                entry = zipfile.ZipInfo(name)
                entry.external_attr = mode << 16
                wheel.writestr(entry, "outside")
            release = {"version": "test", "runtime": {}, "busybox": {}}
            with patch.object(runner, "download", return_value=archive.getvalue()):
                with self.assertRaises(RuntimeError):
                    runner.install_runtime(self.cache, release)
            self.assertFalse((self.root / "escaped").exists())
            self.assertFalse((self.cache / "test").exists())

    def test_verified_installation_is_atomic_and_reused(self):
        archive = io.BytesIO()
        with zipfile.ZipFile(archive, "w") as wheel:
            wheel.writestr("virtme/guest/virtme-init", "fixture")
            wheel.writestr("virtme/__init__.py", "")
            wheel.writestr("virtme/resources.py", "fixture resources")
            wheel.writestr("virtme/commands/run.py", "fixture runner")
        package = io.BytesIO()
        with tarfile.open(fileobj=package, mode="w:gz") as bundle:
            member = tarfile.TarInfo("bin/busybox.static")
            member.size = 7
            bundle.addfile(member, io.BytesIO(b"busybox"))
        release = {
            "version": "test",
            "runtime": {},
            "busybox": {"member": "bin/busybox.static"},
        }
        artifacts = [archive.getvalue(), package.getvalue()]
        with patch.object(runner, "download", side_effect=artifacts * 3) as download:
            runtime = runner.install_runtime(self.cache, release)
            self.assertEqual(runner.install_runtime(self.cache, release), runtime)
            self.assertEqual(download.call_count, 2)

            # The marker may outlive package files in the temporary cache.
            resources = runtime / "virtme/resources.py"
            resources.unlink()
            self.assertEqual(runner.install_runtime(self.cache, release), runtime)
            self.assertEqual(resources.read_text(), "fixture resources")

            # A half-written marker or package must also be recoverable.
            (runtime / "installed.json").write_text("{")
            self.assertEqual(runner.install_runtime(self.cache, release), runtime)
            self.assertEqual(download.call_count, 6)

        self.assertEqual((runtime / "busybox").read_bytes(), b"busybox")
        self.assertEqual(stat.S_IMODE((runtime / "busybox").stat().st_mode), 0o700)
        marker = json.loads((runtime / "installed.json").read_text())
        self.assertEqual(marker.pop("files")["virtme/__init__.py"], 0)
        self.assertEqual(marker, release)

    def test_command_data_and_host_paths_never_become_hypervisor_options(self):
        workspace = self.root / "project 'quoted',option = value"
        temporary = self.root / "temporary"
        workspace.mkdir()
        temporary.mkdir()
        runtime = self.cache / "runtime"
        runtime.mkdir()
        (runtime / "busybox").write_bytes(b"busybox")
        command = "#" + "x" * 150000 + "\nprintf done\n"
        request = {
            "workspace": str(workspace),
            "temporaryDirectory": str(temporary),
            "command": command,
            "network": False,
        }
        request.update(agentId="agent-a", projectId="project-a")
        scope = runner.scope_directory(self.cache, request)
        control = scope / "session"
        configuration = {
            "guest": "guest",
            "init": "init",
            "streams": "streams",
            "terminal": "terminal",
            "runnerHash": "fixture",
        }
        runner.prepare_control(control, configuration, runtime, request)
        with patch.object(runner, "ensure_session", return_value=control):
            invocation = runner.stage(
                self.cache, request, configuration, None
            )
        self.assertEqual((invocation / "command.sh").read_text(), command)
        self.assertEqual((control / "workspace").resolve(), workspace)
        self.assertFalse(runner.within(workspace, invocation))
        with patch.object(
            runner.shutil, "which", return_value="/usr/bin/qemu-system-x86_64"
        ):
            arguments = runner.virtme_arguments(
                runtime, Path("/boot/kernel"), control, request
            )
        self.assertNotIn(command, arguments)
        self.assertFalse(any(str(workspace) in argument for argument in arguments))
        self.assertIn("microvm", arguments)
        self.assertIn("--show-boot-console", arguments)
        self.assertNotIn("--disable-kvm", arguments)
        # The persistent VM has a NIC. Per-action network namespaces enforce
        # individual approvals without rebooting or inheriting a past grant.
        self.assertIn("--net", arguments)

        request["vcpus"] = 16
        with patch.object(
            runner.shutil, "which", return_value="/usr/bin/qemu-system-x86_64"
        ):
            arguments = runner.virtme_arguments(
                runtime, Path("/boot/kernel"), control, request
            )
        self.assertEqual(arguments[arguments.index("--cpus") + 1], "16")

        del request["vcpus"]
        request["provision"] = True
        with patch.object(
            runner.shutil, "which", return_value="/usr/bin/qemu-system-x86_64"
        ):
            arguments = runner.virtme_arguments(
                runtime, Path("/boot/kernel"), control, request
            )
        self.assertNotIn("--net", arguments)
        self.assertEqual(arguments[arguments.index("--cpus") + 1], "2")

    def test_reused_pid_is_not_treated_as_the_old_supervisor(self):
        reference = runner.process_reference()
        self.assertTrue(runner.alive(json.dumps(reference)))
        reference["started"] = str(int(reference["started"]) - 1)
        self.assertFalse(runner.alive(json.dumps(reference)))
        self.assertFalse(runner.alive("not a process"))
        self.assertFalse(runner.alive(str(os.getpid())))

    def cached_session(self):
        scope = self.root / "agent"
        control = scope / "session"
        (control / "requests").mkdir(parents=True)
        configuration = {"runnerHash": "fixture"}
        cpus = runner.available_vcpus()
        (control / "version").write_text(runner.session_identity(configuration, {}, cpus))
        (control / "supervisor.pid").write_text(json.dumps(runner.process_reference()))
        (control / "ready.json").write_text("{}")
        (control / "request.json").write_text(json.dumps({}))
        return scope, control, configuration

    def test_cached_supervisor_does_not_prove_guest_dispatcher_is_alive(self):
        scope, control, configuration = self.cached_session()

        with (
            patch.object(runner, "stop_session") as stop,
            patch.object(runner, "guest_responding", return_value=False),
        ):
            with self.assertRaises(runner.RecoveryRequired) as failure:
                runner.ensure_session(scope, configuration, None, {})
            self.assertEqual(failure.exception.reason, "unresponsive")
            stop.assert_not_called()
        (control / "heartbeat").touch()
        with (
            patch.object(runner, "stop_session") as stop,
            patch.object(runner, "guest_responding", return_value=True),
        ):
            self.assertEqual(
                runner.ensure_session(scope, configuration, None, {}),
                control,
            )
            stop.assert_not_called()

    def test_healthy_running_jobs_defer_an_implementation_change(self):
        scope, control, configuration = self.cached_session()
        job = control / "requests" / "job"
        job.mkdir()
        (job / "started").touch()
        (job / "client.pid").write_text(json.dumps(runner.process_reference()))
        for updated in (configuration, dict(configuration, runnerHash="updated")):
            with (
                self.subTest(updated=updated),
                patch.object(runner, "stop_session") as stop,
                patch.object(runner, "guest_responding", return_value=True),
            ):
                self.assertEqual(
                    runner.ensure_session(scope, updated, None, {}), control
                )
                stop.assert_not_called()
        for responsive, changed, reason in [
            (False, configuration, "guest_busy"),
            (True, dict(configuration, gpu=True), "configuration_changed"),
        ]:
            with (
                self.subTest(reason=reason),
                patch.object(runner, "guest_responding", return_value=responsive),
                patch.object(runner, "stop_session") as stop,
            ):
                with self.assertRaises(runner.RecoveryRequired) as failure:
                    runner.ensure_session(scope, changed, None, {})
                self.assertEqual(failure.exception.reason, reason)
                stop.assert_not_called()
        (job / "cancel").touch()
        self.assertFalse(runner.active_invocations(control))
        (job / "cancel").unlink()
        (job / "status").write_text("0")
        self.assertFalse(runner.active_invocations(control))

    def test_delayed_health_response_keeps_staged_invocation_on_same_vm(self):
        scope, control, configuration = self.cached_session()
        job = control / "requests" / "staged"
        job.mkdir()
        (job / "request.json").write_text("{}")
        updated = dict(configuration, runnerHash="updated")
        with (
            patch.object(runner, "guest_responding", side_effect=[False, True]) as probe,
            patch.object(runner, "stop_session") as stop,
        ):
            self.assertEqual(runner.ensure_session(scope, updated, None, {}), control)
            self.assertEqual(probe.call_count, 2)
            stop.assert_not_called()
        os.utime(job, (1, 1))
        self.assertFalse(runner.active_invocations(control))

    def test_cpu_affinity_change_applies_after_running_jobs_finish(self):
        scope, control, configuration = self.cached_session()
        (control / "version").write_text(runner.session_identity(configuration, {}, 2))

        class RestartRequested(Exception):
            pass

        with (
            patch.object(runner.os, "sched_getaffinity", return_value={0, 2, 4, 6}, create=True),
            patch.object(runner, "guest_responding", return_value=True),
            patch.object(runner, "active_invocations", return_value=True) as active,
            patch.object(runner, "stop_session", side_effect=RestartRequested) as stop,
        ):
            self.assertEqual(
                runner.ensure_session(scope, configuration, None, {}), control
            )
            stop.assert_not_called()
            active.return_value = False
            with self.assertRaises(RestartRequested):
                runner.ensure_session(scope, configuration, None, {})
            stop.assert_called_once_with(scope)

    def test_warm_session_never_claims_a_vm_boot(self):
        scope, control, configuration = self.cached_session()
        output = io.StringIO()
        with (
            patch.object(runner, "guest_responding", return_value=True),
            patch.object(runner.os, "fork") as fork,
            redirect_stderr(output),
        ):
            self.assertEqual(runner.ensure_session(
                scope, configuration, None, {"startupProgress": True}), control)
        fork.assert_not_called()
        self.assertEqual(output.getvalue(), "")
        self.assertEqual(runner.session_identity(configuration, {}, 2),
                         runner.session_identity(configuration, {"startupProgress": True}, 2))

    def test_boot_phase_is_emitted_only_after_new_supervisor_is_forked(self):
        for observe in (False, True):
            with self.subTest(observe=observe):
                scope = self.root / ("boot-observed" if observe else "boot-quiet")
                scope.mkdir()
                (scope / "root.qcow2").write_bytes(b"existing test disk")
                output = io.StringIO()
                execution = {"agentId": "agent", "projectId": "project", "startupProgress": observe,
                             "temporaryDirectory": str(self.root / "scratch")}

                def prepare(control, configuration, runtime, request):
                    self.assertNotIn("startupProgress", request)
                    control.mkdir()
                    (control / "ready.json").write_text(json.dumps({
                        "bootId": "11111111-2222-3333-4444-555555555555", "os": "fedora"}))

                with (
                    patch.object(runner, "prepare_control", side_effect=prepare),
                    patch.object(runner, "ensure_ready", return_value=(None, None, None)),
                    patch.object(runner.os, "fork", return_value=1234) as fork,
                    redirect_stderr(output),
                ):
                    runner.ensure_session(scope, {"runnerHash": "test"}, None, execution)
                fork.assert_called_once()
                self.assertEqual(output.getvalue(),
                                 "ZENTRALE_STARTUP_PHASE vm_starting\n" if observe else "")

    def test_health_reply_proves_progress_despite_clock_skew(self):
        import threading
        import time

        _, control, _ = self.cached_session()
        (control / "heartbeat").touch()
        os.utime(control / "heartbeat", (1, 1))

        def respond():
            while not (control / "health.request").exists():
                time.sleep(0.001)
            nonce = json.loads((control / "health.request").read_text())["nonce"]
            runner.atomic_json(control / "health.response", {"nonce": nonce})

        worker = threading.Thread(target=respond)
        worker.start()
        self.assertTrue(runner.guest_responding(control))
        worker.join(timeout=1)
        self.assertFalse(worker.is_alive())

    def test_stale_health_reply_does_not_prove_progress(self):
        _, control, _ = self.cached_session()
        (control / "heartbeat").touch()
        runner.atomic_json(control / "health.response", {"nonce": "old"})
        with (
            patch.object(runner.time, "monotonic", side_effect=[0, 0, 6]),
            patch.object(runner.time, "sleep"),
        ):
            self.assertFalse(runner.guest_responding(control))

    def test_workspace_health_requires_a_workspace_reply_even_with_a_live_heartbeat(self):
        _, control, _ = self.cached_session()
        (control / "ready.json").write_text('{"workspaceHealth": true}')
        heartbeat = control / "heartbeat"
        heartbeat.touch()

        for healthy in (False, True):
            with self.subTest(healthy=healthy):
                def respond(_):
                    request = json.loads((control / "health.request").read_text())
                    self.assertTrue(request["checkWorkspace"])
                    runner.atomic_json(
                        control / "health.response",
                        {"nonce": request["nonce"], "workspace": healthy},
                    )
                    os.utime(heartbeat, (1, heartbeat.stat().st_mtime + 1))

                with (
                    patch.object(runner.time, "monotonic", side_effect=[0, 0, 0, 6]),
                    patch.object(runner.time, "sleep", side_effect=respond),
                ):
                    self.assertEqual(runner.guest_responding(control, check_workspace=True), healthy)

    def test_scope_is_stable_but_separates_agents_and_projects(self):
        execution = {
            "agentId": "agent-a",
            "projectId": "project-a",
            "workspace": "/work/project",
            "temporaryDirectory": "/tmp/agent-a",
        }
        first = runner.scope_directory(self.cache, execution)
        self.assertEqual(first, runner.scope_directory(self.cache, execution))
        self.assertNotEqual(
            first,
            runner.scope_directory(self.cache, dict(execution, agentId="agent-b")),
        )
        self.assertNotEqual(
            first,
            runner.scope_directory(self.cache, dict(execution, projectId="project-b")),
        )
        with self.assertRaises(RuntimeError):
            runner.scope_directory(
                self.cache, dict(execution, workspace="/another/project")
            )
        for forged in ("../agent-b", "", "/agent", "a" * 81):
            with self.subTest(forged=forged), self.assertRaises(RuntimeError):
                runner.scope_directory(self.cache, dict(execution, agentId=forged))

    def test_run_accepts_the_request_staged_for_a_shared_project(self):
        execution = {
            "agentId": "project-example",
            "projectId": "example",
            "installationId": "a" * 32,
            "workspace": str(self.root / "work"),
            "temporaryDirectory": str(self.root / "temporary"),
            "command": "printf done",
        }
        for agent, namespace in (("project-example", "projects"), ("legacy", "agents")):
            with self.subTest(namespace=namespace):
                execution["agentId"] = agent
                scope = runner.scope_directory(self.cache, execution)
                self.assertEqual(scope.parent, self.cache / namespace)
                with patch.object(runner, "ensure_session", return_value=scope / "session"):
                    invocation = runner.stage(self.cache, execution, {}, None)
                self.assertEqual((invocation / "command.sh").read_text(), execution["command"])
                with (
                    patch.object(runner.sys, "argv", ["runner", "run", "{}", str(invocation)]),
                    patch.object(runner, "guard_parent"),
                    patch.object(runner, "runtime_caches", return_value=(self.cache,)),
                    patch.object(runner, "run_invocation", return_value=0) as run,
                ):
                    self.assertEqual(runner.main(), 0)
                run.assert_called_once_with(invocation)

    def test_run_rejects_redirected_and_unstaged_project_requests(self):
        requests = self.cache / "projects" / ("a" * 64) / "session" / "requests"
        requests.mkdir(parents=True)
        target = self.root / "outside"
        target.mkdir()
        link = requests / ("b" * 32)
        link.symlink_to(target, target_is_directory=True)
        missing = requests / ("c" * 32)
        invalid = (
            self.cache / "projects" / ("a" * 64) / "other" / "requests" / ("d" * 32),
            self.cache / "projects" / "not-a-scope" / "session" / "requests" / ("d" * 32),
            self.root / "requests" / ("d" * 32),
            link,
        )
        with (
            patch.object(runner, "guard_parent"),
            patch.object(runner, "runtime_caches", return_value=(self.cache,)),
            patch.object(runner, "run_invocation") as run,
        ):
            for path in invalid:
                with (
                    self.subTest(path=path),
                    patch.object(runner.sys, "argv", ["runner", "run", "{}", str(path)]),
                    self.assertRaisesRegex(RuntimeError, "invalid MicroVM invocation path"),
                ):
                    runner.main()
            with (
                patch.object(runner.sys, "argv", ["runner", "run", "{}", str(missing)]),
                self.assertRaises(runner.InvocationInterrupted),
            ):
                runner.main()
        self.assertFalse(missing.exists())
        run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
