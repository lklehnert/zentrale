"""Managed, unprivileged QEMU/KVM runner. Only this trusted code runs on the host.

virtme-ng supplies the guest boot and I/O protocol. Its pinned wheel is kept
unmodified, with its license, outside every guest-writable filesystem export.
"""

import ctypes
import base64
import errno
import fcntl
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import re
import resource
import runpy
import secrets
import shlex
import shutil
import signal
import stat
import subprocess
import sys
import socket
import tarfile
import tempfile
import time
import urllib.request
import urllib.error
import zipfile
import zlib
import threading
import traceback

from project_scratch import (
    offload_available, offload_project_scratch, resolve_project_scratch,
    run_storage_command, scratch_backing,
)
from memory import DEFAULT_RAM, HOTPLUG_BLOCK, HOTPLUG_DEVICE, MIB, MemoryController, memory_budget


UNAVAILABLE = 78
RECOVERY_REQUIRED = 75
STARTUP_FAILED = 76
INVOCATION_INTERRUPTED = 77
STORAGE_FULL = 79
CPU_LIMIT = 80
CPU_LIMIT_MESSAGE = "MicroVM stopped before the pool CPU time limit. The project disk was retained. Check the pool policy before starting new work."
CHAT_IMAGE_LIFETIME = 14 * 24 * 60 * 60
STARTUP_TIMEOUT = 1080
KERNEL_BOOT_TIMEOUT = 75
RETRY_BOOT_CPUS = 2
BOOT_CPU_HINT_TTL = 3600
GUEST_STARTUP_PHASES = (
    "vm_allocating_memory", "vm_preparing_guest", "vm_installing_packages", "vm_preparing_tools",
)
CONTROL_PROTOCOL = 1
MAX_MICROVM_CPUS = 288  # QEMU's microvm machine limit.
SYSTEM_PATH = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
MAX_DOWNLOAD_BYTES = 8 * 1024 * 1024
MAX_KERNEL_EXTRACT_BYTES = 256 * 1024 * 1024
BALLOON_DEVICE = "virtio-balloon-device"
RUNTIME_REQUIRED_FILES = {
    "busybox", "virtme/__init__.py", "virtme/resources.py", "virtme/commands/run.py",
}


class CPUTimeLimit(RuntimeError):
    def __init__(self):
        super().__init__(CPU_LIMIT_MESSAGE)


def pool_cpu_limit(configuration):
    if not configuration.get("pool"):
        return None
    # Site monitors can impose a per-process CPU budget outside RLIMIT_CPU.
    # Never infer one site's limit from its hostname or elapsed wall time.
    soft, hard = resource.getrlimit(resource.RLIMIT_CPU)
    limits = [limit for limit in (soft, hard) if limit != resource.RLIM_INFINITY]
    if minutes := configuration.get("vmCpuMinutes"):
        limits.append(minutes * 60)
    return min(limits, default=None)


class QemuCPUTime:
    def __init__(self, control, group, request):
        self.control, self.group = control, group
        self.limit = request.get("cpuLimitSeconds")
        self.next_sample = 0
        self.ticks = os.sysconf("SC_CLK_TCK")
        if self.limit is not None:
            # Include the 8 second cooperative shutdown window, sampling delay
            # and QEMU's I/O thread. Bound the reserve for very short limits.
            reserve = min(self.limit / 5, 10 * (request.get("vcpus", 2) + 1))
            self.threshold = self.limit - reserve

    def exhausted(self):
        if self.limit is None or time.monotonic() < self.next_sample:
            return False
        self.next_sample = time.monotonic() + 1
        try:
            pid_text = (self.control / "qemu.pid").read_text().strip()
            if not pid_text:  # QEMU opens the file before writing its PID.
                return False
            pid = int(pid_text)
            fields = (Path("/proc") / str(pid) / "stat").read_text().rsplit(") ", 1)[1].split()
        except (FileNotFoundError, ProcessLookupError):
            return False  # QEMU has not yet started or is already exiting.
        if fields[0] == "Z" or int(fields[2]) != self.group:
            return False
        # /proc/PID/stat utime + stime covers all vCPU threads. Guest time
        # is already included in utime and must not be added a second time.
        return int(fields[11]) + int(fields[12]) >= self.threshold * self.ticks


def check_cpu_stop(control):
    if (control / "cpu-limit").exists():
        raise CPUTimeLimit()


class UnavailableError(RuntimeError):
    """No supported local VM prerequisites; auto may select Bubblewrap."""


class RecoveryRequired(RuntimeError):
    """The application must account for interrupted jobs before restarting."""

    def __init__(self, reason):
        self.reason = reason
        super().__init__("managed environment requires recovery: " + reason)


class StartupFailure(RuntimeError):
    """An interrupted cold boot may be retried without replacing its disk."""

    def __init__(self, reason, diagnostic):
        self.reason = reason
        super().__init__("Fedora MicroVM startup failed: " + reason + "\n" + diagnostic)


class InvocationInterrupted(RuntimeError):
    """An invocation lost its VM generation; its command must not be replayed."""

    def __init__(self, reason):
        self.reason = reason
        super().__init__(
            "the Fedora MicroVM connection was interrupted; its disk is retained"
        )


def gpu_devices(configuration):
    addresses = configuration.get("gpuDevices", [])
    if not isinstance(addresses, list) or len(addresses) > 16:
        raise RuntimeError("gpu_devices must be a list of at most 16 PCI addresses")
    return addresses


def vfio_helpers(configuration):
    namespace = {"__name__": "zentrale_vfio"}
    exec(configuration["vfio"], namespace)
    return namespace


def nvidia_helpers(configuration):
    namespace = {"__name__": "zentrale_nvidia"}
    exec(configuration["nvidia"], namespace)
    return namespace


def resolve_gpu_configuration(configuration):
    addresses = gpu_devices(configuration)
    if configuration.get("gpu") and not addresses:
        try:
            return dict(
                configuration,
                gpuDevices=vfio_helpers(configuration)["discover_devices"](),
            )
        except RuntimeError as vfio_error:
            if "nvidia" not in configuration:
                raise
            try:
                inventory = nvidia_helpers(configuration)["discover"]()
            except (OSError, RuntimeError) as error:
                raise RuntimeError(
                    str(vfio_error) + "; NVIDIA forwarding: " + str(error)
                ) from error
            return dict(configuration, gpuBackend="nvidia", gpuInventory=inventory)
    return configuration


def storage_mounts(execution, configured=None):
    mounts = execution.get("storage") or []
    if not isinstance(mounts, list) or len(mounts) > 8:
        raise RuntimeError("invalid project storage mounts")

    ids = set()
    for entry in mounts:
        identifier = entry.get("id", "")
        source = Path(entry.get("hostPath", ""))
        if (
            not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,79}", identifier)
            or identifier in ids
        ):
            raise RuntimeError("invalid project storage id")
        ids.add(identifier)
        if entry.get("guestPath") != "/mnt/zentrale-storage/" + identifier:
            raise RuntimeError("invalid project storage guest path")
        if (
            not source.is_absolute()
            or source.is_symlink()
            or source.name != "project-" + execution["projectId"]
            or not source.is_dir()
        ):
            raise RuntimeError(
                "project storage must be an existing managed project directory"
            )

    if configured is not None and ids != {entry["id"] for entry in configured}:
        raise RuntimeError("configured project storage has not been prepared")
    return mounts


def prerequisites(configuration=None):
    configuration = configuration or {}
    addresses = gpu_devices(configuration)
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        raise UnavailableError("managed MicroVMs currently require Linux x86_64")
    if sys.version_info < (3, 10):
        raise UnavailableError("managed MicroVMs require Python 3.10 or newer")

    try:
        descriptor = os.open("/dev/kvm", os.O_RDWR | os.O_CLOEXEC)
        try:
            if fcntl.ioctl(descriptor, 0xAE00, 0) != 12:
                raise UnavailableError("unsupported KVM API")
        finally:
            os.close(descriptor)
    except OSError as error:
        raise UnavailableError("KVM cannot be opened: " + str(error)) from error

    for name in (
        "qemu-system-x86_64",
        "qemu-img",
        "mkfs.ext4",
        "tar",
        "modprobe",
        "bash",
        "mount",
    ):
        if shutil.which(name, path=SYSTEM_PATH) is None:
            raise UnavailableError("required MicroVM command is missing: " + name)

    # Virtme detects the guest kernel version with file, then falls back to
    # strings. Minimal runtime images can be missing both.
    if not any(shutil.which(name, path=SYSTEM_PATH) for name in ("file", "strings")):
        raise UnavailableError("detecting the MicroVM kernel version requires file or strings")

    machines = subprocess.run(
        [shutil.which("qemu-system-x86_64", path=SYSTEM_PATH), "-machine", "help"],
        check=True,
        capture_output=True,
        text=True,
        timeout=10,
    )
    if not any(line.startswith("microvm ") for line in machines.stdout.splitlines()):
        raise UnavailableError("installed QEMU does not provide the microvm machine")

    if addresses:
        features = subprocess.run(
            [shutil.which("qemu-system-x86_64", path=SYSTEM_PATH), "-device", "help"],
            check=True,
            capture_output=True,
            text=True,
            timeout=10,
        )
        if 'name "vfio-pci"' not in features.stdout:
            raise RuntimeError(
                "installed QEMU does not provide vfio-pci GPU passthrough"
            )
        vfio_helpers(configuration)["inspect_devices"](addresses, probe_groups=False)
    return (
        compatible_host_kernel(pci=True)
        if addresses or configuration.get("gpuBackend")
        else compatible_host_kernel()
    )


def compatible_host_kernel(pci=False):
    version = platform.release()
    kernel = Path("/boot/vmlinuz-" + version)
    if not kernel.is_file() or not os.access(kernel, os.R_OK):
        return None

    # Drivers alone do not guarantee the namespaces used by reviewed commands.
    # When a distro exposes its config, reject explicitly disabled features too.
    config = Path("/boot/config-" + version)
    try:
        if config.is_file():
            settings = config.read_text(encoding="ascii")
        elif Path("/proc/config.gz").is_file():
            with gzip.open("/proc/config.gz", "rt", encoding="ascii") as stream:
                settings = stream.read()
        else:
            settings = ""
    except OSError:
        settings = ""

    required = [
        "NAMESPACES",
        "PID_NS",
        "NET_NS",
        "USER_NS",
        "CGROUPS",
        "CGROUP_PIDS",
        "MEMCG",
        "DEVTMPFS",
        "TMPFS",
        "PROC_FS",
        "SYSFS",
    ]
    if pci:
        required += ["PCI", "PCI_MSI", "ACPI"]
    for name in required:
        if "# CONFIG_" + name + " is not set" in settings:
            return None

    try:
        if pci:
            check_guest_kernel_modules(pci=True)
        else:
            check_guest_kernel_modules()
    except RuntimeError:
        return None
    return kernel


def check_guest_kernel_modules(root=Path("/"), version=None, pci=False):
    # A readable kernel and KVM alone do not establish that the guest can boot.
    # Probe without loading modules or executing host modprobe install hooks.
    modprobe = shutil.which("modprobe", path=SYSTEM_PATH)
    for module in (
        "9p",
        "9pnet_virtio",
        "virtio_mmio",
        "virtio_console",
        "virtio_blk",
        "ext4",
        "virtio_net",
        "tun",
        "bridge",
        "veth",
        "nf_tables",
        "nft_chain_nat",
        "nft_masq",
        "nft_ct",
        "nft_fib_inet",
        "overlay",
    ) + (("virtio_pci",) if pci else ()):
        result = subprocess.run(
            [
                modprobe,
                "--config",
                "/dev/null",
                "--dirname",
                str(root),
                "--set-version",
                version or platform.release(),
                "--dry-run",
                "--show-depends",
                "--",
                module,
            ],
            capture_output=True,
            text=True,
            timeout=5,
        )
        if result.returncode != 0:
            raise RuntimeError(
                "guest kernel "
                + (version or platform.release())
                + " cannot run managed MicroVMs: required kernel support is missing: "
                + module
                + "\n"
                + result.stderr.strip()[-1000:]
            )


def within(directory, candidate):
    return candidate == directory or directory in candidate.parents


def private_directory(directory, *, create=True):
    if create:
        directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    metadata = directory.lstat()
    if (
        not stat.S_ISDIR(metadata.st_mode)
        or metadata.st_uid != os.getuid()
        or metadata.st_mode & 0o077
    ):
        raise RuntimeError(
            "MicroVM cache must be a private directory owned by the SSH user: "
            + str(directory)
        )
    return directory.resolve()


def disk_cache_directory():
    local = os.environ.get("ZENTRALE_LOCAL_VM_ROOT")
    if local:
        return Path(local) / "disks"
    return Path("/var/tmp") / ("zentrale-microvm-disks-" + str(os.getuid()))


def runtime_caches():
    local = os.environ.get("ZENTRALE_LOCAL_VM_ROOT")
    if local:
        return (Path(local) / "runtime",)
    return (
        Path("/tmp") / ("zentrale-microvm-" + str(os.getuid())),
        Path("/var/tmp") / ("zentrale-microvm-runtime-" + str(os.getuid())),
    )


def cache_directory(writable_roots=()):
    caches = runtime_caches()
    # Protect both runtime locations even on hosts still using the old cache.
    for description, storage in (
        ("MicroVM disk cache", disk_cache_directory()),
        ("daemon runtime storage", Path("/var/tmp") / ("zentrale-daemon-data-" + str(os.getuid()))),
        *(("MicroVM cache", cache) for cache in caches),
    ):
        storage = storage.resolve()
        if any(within(root, storage) or within(storage, root) for root in writable_roots):
            raise RuntimeError(f"the writable workspace overlaps the protected {description}: {storage}")
    if len(caches) == 2 and offload_available(caches[0].parent, caches[1].parent):
        return private_directory(caches[1])
    return private_directory(caches[0])


class AlpinePackageUnavailable(RuntimeError):
    """A repository update removed a package from a cached index."""


def gzip_member(data, limit):
    """Split APKv2's concatenated gzip streams without inflating package data."""
    stream = zlib.decompressobj(16 + zlib.MAX_WBITS)
    try:
        expanded = stream.decompress(data, limit + 1)
    except zlib.error as error:
        raise RuntimeError("invalid Alpine gzip stream") from error
    if len(expanded) > limit or not stream.eof:
        raise RuntimeError("Alpine metadata is truncated or exceeds its size limit")
    end = len(data) - len(stream.unused_data)
    return data[:end], expanded, stream.unused_data


def alpine_member(data, name, limit):
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as archive:
        matches = [member for member in archive if member.name == name]
        if len(matches) != 1 or not matches[0].isfile() or matches[0].size > limit:
            raise RuntimeError("invalid Alpine metadata member: " + name)
        return archive.extractfile(matches[0]).read()


def verified_alpine_index(data, settings):
    _, signatures, signed = gzip_member(data, 64 * 1024)
    compressed, index, remainder = gzip_member(signed, 16 * 1024 * 1024)
    if remainder:
        raise RuntimeError("unexpected data after the Alpine repository index")
    # Trust only keys shipped with Zentrale, never keys supplied by the index.
    for name, key in settings["keys"].items():
        try:
            signature = alpine_member(signatures, ".SIGN.RSA." + name, 8192)
        except RuntimeError:
            continue
        # APKv2 uses RSASSA-PKCS1-v1_5 with SHA-1 over the compressed index.
        # Compare the *entire* encoded message, including all padding and DER.
        # Only public-key verification is performed; no host crypto tool needed.
        modulus, exponent = int(key["n"], 16), key["e"]
        width = (modulus.bit_length() + 7) // 8
        value = int.from_bytes(signature, "big")
        if width < 256 or len(signature) != width or value >= modulus:
            continue
        digest = (
            bytes.fromhex("3021300906052b0e03021a05000414")
            + hashlib.sha1(compressed).digest()
        )
        expected = (
            b"\x00\x01" + b"\xff" * (width - len(digest) - 3) + b"\x00" + digest
        )
        if pow(value, exponent, modulus).to_bytes(width, "big") == expected:
            return alpine_member(index, "APKINDEX", 16 * 1024 * 1024).decode("utf-8")
    raise RuntimeError("Alpine repository index failed signature verification")


def alpine_index(cache, settings, refresh=False):
    identity = hashlib.sha256(
        json.dumps(settings, sort_keys=True).encode()
    ).hexdigest()[:24]
    path = cache / ("alpine-index-" + identity + ".tar.gz")
    if path.is_file() and not refresh:
        return verified_alpine_index(path.read_bytes(), settings)
    request = urllib.request.Request(
        settings["repository"] + "/APKINDEX.tar.gz",
        headers={"Cache-Control": "no-cache"},
    )
    with urllib.request.urlopen(request, timeout=60) as response:
        data = response.read(4 * 1024 * 1024 + 1)
    if len(data) > 4 * 1024 * 1024:
        raise RuntimeError("Alpine repository index exceeds its download limit")
    index = verified_alpine_index(data, settings)
    temporary = path.with_suffix(".download")
    try:
        temporary.write_bytes(data)
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)
    return index


def resolve_alpine_release(cache, release, refresh=False):
    if "alpine" not in release:
        return release
    settings = release["alpine"]
    entries = {}
    for record in alpine_index(cache, settings, refresh).strip().split("\n\n"):
        entry = dict(line.split(":", 1) for line in record.splitlines() if ":" in line)
        name = entry.get("P")
        if name in entries:
            raise RuntimeError("ambiguous Alpine package in repository index: " + name)
        entries[name] = entry
    resolved = json.loads(json.dumps(release))
    for artifact in (
        resolved["busybox"], resolved["kernel"],
        resolved["nvidia"]["headers"], resolved["nvidia"]["musl"],
    ):
        name = artifact["package"]
        entry = entries.get(name, {})
        version = entry.get("V", "")
        checksum = entry.get("C", "")
        if (
            not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.+~-]*-r[0-9]+", version)
            or entry.get("A") != "x86_64"
            or not re.fullmatch(r"Q1[A-Za-z0-9+/]{27}=", checksum)
            or not entry.get("S", "").isdigit()
            or not 0 < int(entry["S"]) <= 64 * 1024 * 1024
        ):
            raise RuntimeError("missing or invalid Alpine repository package: " + name)
        artifact["url"] = settings["repository"] + "/" + name + "-" + version + ".apk"
        artifact["apk"] = {
            "name": name, "version": version, "checksum": checksum,
            "size": int(entry["S"]), "arch": entry["A"],
        }
    kernel, headers = resolved["kernel"], resolved["nvidia"]["headers"]
    if (
        kernel["apk"]["version"] != headers["apk"]["version"]
        or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+-r[0-9]+", kernel["apk"]["version"])
    ):
        raise RuntimeError("Alpine guest kernel and headers do not match")
    version = kernel["apk"]["version"].replace("-r", "-") + "-virt"
    kernel["version"] = headers["version"] = version
    kernel["config"] = "boot/config-" + version
    return resolved


def verify_alpine_package(data, artifact):
    """Return only the data archive authenticated by the signed index."""
    expected = artifact["apk"]
    if len(data) != expected["size"]:
        raise RuntimeError("Alpine package failed size verification")
    # Skip the package signature stream. The verified index authenticates the
    # control archive, whose datahash then authenticates the data archive.
    _, _, remaining = gzip_member(data, 64 * 1024)
    control, metadata, payload = gzip_member(remaining, 1024 * 1024)
    checksum = "Q1" + base64.b64encode(hashlib.sha1(control).digest()).decode("ascii")
    if checksum != expected["checksum"]:
        raise RuntimeError("Alpine package failed control checksum verification")
    info = alpine_member(metadata, ".PKGINFO", 1024 * 1024).decode("utf-8")
    fields = {}
    for line in info.splitlines():
        key, separator, value = line.partition(" = ")
        if separator and key in ("pkgname", "pkgver", "arch", "datahash"):
            if key in fields:
                raise RuntimeError("duplicate Alpine package metadata: " + key)
            fields[key] = value
    if any(fields.get(key) != expected[value] for key, value in (
        ("pkgname", "name"), ("pkgver", "version"), ("arch", "arch"),
    )):
        raise RuntimeError("Alpine package identity does not match the repository index")
    if not payload or hashlib.sha256(payload).hexdigest() != fields.get("datahash"):
        raise RuntimeError("Alpine package failed data SHA-256 verification")
    return payload


def download(artifact, limit=None):
    limit = MAX_DOWNLOAD_BYTES if limit is None else limit
    try:
        with urllib.request.urlopen(artifact["url"], timeout=60) as response:
            data = response.read(limit + 1)
    except urllib.error.HTTPError as error:
        if "apk" in artifact and error.code in (404, 410):
            error.close()
            raise AlpinePackageUnavailable(
                "Alpine package disappeared: " + artifact["url"]
            ) from error
        raise
    if len(data) > limit:
        raise RuntimeError("MicroVM runtime download exceeds its size limit")
    if "apk" in artifact:
        return verify_alpine_package(data, artifact)
    if hashlib.sha256(data).hexdigest() != artifact["sha256"]:
        raise RuntimeError("MicroVM runtime download failed SHA-256 verification")
    return data


def install_kernel(cache, artifact):
    """Install a guest-only kernel, never host packages or host modules."""
    version = artifact["version"]
    if not re.fullmatch(r"[A-Za-z0-9_.+-]+", version) or version in (".", ".."):
        raise RuntimeError("invalid managed guest kernel version")
    digest = hashlib.sha256(json.dumps(artifact, sort_keys=True).encode()).hexdigest()
    destination = cache / ("kernel-" + version + "-" + digest[:12] + "-v2")
    kernel = destination / "boot" / ("vmlinuz-" + version)
    installed = {"artifact": artifact}
    if (destination / "lib/modules" / version).is_dir() and installation_matches(
        destination, installed
    ):
        return kernel

    with tempfile.TemporaryDirectory(prefix="kernel-install-", dir=cache) as temporary:
        staging = Path(temporary)
        # Expose both paths for hosts whose kmod uses /usr/lib/modules.
        (staging / "usr/lib/modules").mkdir(parents=True)
        (staging / "lib").symlink_to("usr/lib", target_is_directory=True)
        data = download(artifact, limit=64 * 1024 * 1024)
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as package:
            extracted = 0
            decompressed = False
            for index, member in enumerate(package):
                if index >= 20000:
                    raise RuntimeError("guest kernel archive has too many members")
                path = Path(member.name)
                if path.is_absolute() or ".." in path.parts:
                    raise RuntimeError("unsafe path in the guest kernel archive")
                if member.name == artifact["member"]:
                    target = staging / "boot" / ("vmlinuz-" + version)
                elif member.name == artifact["config"]:
                    target = staging / "boot" / ("config-" + version)
                elif path.parts[:3] == ("lib", "modules", version):
                    target = staging / "usr" / path
                else:
                    continue
                if member.isdir():
                    target.mkdir(parents=True, exist_ok=True)
                    continue
                if not member.isfile() or not within(staging, target.resolve()):
                    raise RuntimeError("unsafe member in the guest kernel archive")
                compressed_module = target.name.endswith(".ko.gz")
                if compressed_module:
                    target = target.with_suffix("")
                    decompressed = True
                target.parent.mkdir(parents=True, exist_ok=True)
                with package.extractfile(member) as source, target.open("xb") as output:
                    stream = (
                        gzip.GzipFile(fileobj=source) if compressed_module else source
                    )
                    with stream:
                        while chunk := stream.read(1024 * 1024):
                            extracted += len(chunk)
                            if extracted > MAX_KERNEL_EXTRACT_BYTES:
                                raise RuntimeError(
                                    "guest kernel archive exceeds its extraction limit"
                                )
                            output.write(chunk)
                target.chmod(0o600)

        # Validate the staged kernel before publishing it to the shared cache.
        if not (staging / "boot" / kernel.name).is_file():
            raise RuntimeError("guest kernel image is missing from the archive")
        if (
            decompressed
            or not (staging / "lib/modules" / version / "modules.dep").is_file()
        ):
            depmod = shutil.which("depmod", path=SYSTEM_PATH)
            if depmod is None:
                raise RuntimeError(
                    "depmod is required to prepare the fallback guest kernel"
                )
            subprocess.run(
                [depmod, "--basedir", str(staging), version], check=True, timeout=30
            )
        check_guest_kernel_modules(staging, version)

        record_installation(staging, installed)
        if destination.exists():
            shutil.rmtree(destination)
        os.rename(staging, destination)
    return kernel


def installation_matches(destination, identity):
    # The marker can outlive package files in the temporary cache.
    try:
        installed = json.loads((destination / "installed.json").read_bytes())
        files = installed.pop("files")
        if installed != identity or not files:
            return False
        for name, size in files.items():
            metadata = (destination / name).lstat()
            if metadata.st_size != size or not stat.S_ISREG(metadata.st_mode):
                return False
        return True
    except (OSError, ValueError, AttributeError, KeyError, TypeError):
        return False


def record_installation(staging, identity):
    files = {
        str(path.relative_to(staging)): path.stat().st_size
        for path in staging.rglob("*")
        if path.is_file()
    }
    atomic_json(staging / "installed.json", dict(identity, files=files))


def install_runtime(cache, release):
    identity = {key: release[key] for key in ("version", "runtime", "busybox")}
    digest = hashlib.sha256(json.dumps(identity, sort_keys=True).encode()).hexdigest()[:12]
    destination = cache / (release["version"] + "-" + digest)
    if installation_matches(destination, identity):
        return destination
    with tempfile.TemporaryDirectory(prefix="install-", dir=cache) as temporary:
        staging = Path(temporary)
        with zipfile.ZipFile(io.BytesIO(download(release["runtime"]))) as wheel:
            if sum(member.file_size for member in wheel.infolist()) > 32 * 1024 * 1024:
                raise RuntimeError(
                    "MicroVM runtime archive exceeds its extraction limit"
                )
            for member in wheel.infolist():
                target = staging / member.filename
                if not within(staging, target.resolve()) or stat.S_ISLNK(
                    member.external_attr >> 16
                ):
                    raise RuntimeError("unsafe path in the MicroVM runtime archive")
                if member.is_dir():
                    target.mkdir(parents=True, exist_ok=True)
                else:
                    target.parent.mkdir(parents=True, exist_ok=True)
                    target.write_bytes(wheel.read(member))
                    target.chmod((member.external_attr >> 16) & 0o777 or 0o600)
        with tarfile.open(
            fileobj=io.BytesIO(download(release["busybox"])), mode="r:gz"
        ) as package:
            member = package.getmember(release["busybox"]["member"])
            if not member.isfile() or member.size > MAX_DOWNLOAD_BYTES:
                raise RuntimeError("invalid static BusyBox archive member")
            busybox = staging / "busybox"
            busybox.write_bytes(package.extractfile(member).read())
            busybox.chmod(0o700)

        if not all((staging / name).is_file() for name in RUNTIME_REQUIRED_FILES):
            raise RuntimeError("MicroVM runtime archive is missing required files")
        record_installation(staging, identity)
        if destination.exists():
            shutil.rmtree(destination)
        os.rename(staging, destination)
    return destination


def guard_parent(expected_parent):
    # Linux clears this flag on fork. Set it in each VM process before exec so
    # SIGKILL, SSH loss and service shutdown cannot leave a detached QEMU running.
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.prctl(1, signal.SIGKILL, 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), "cannot arm MicroVM parent-death signal")
    if os.getppid() != expected_parent:
        os._exit(125)


def supports_free_page_reporting(qemu):
    return qemu_device_properties(qemu, BALLOON_DEVICE, "free-page-reporting=")


def qemu_device_properties(qemu, device, *properties):
    if qemu is None:
        return False
    try:
        features = subprocess.run(
            [qemu, "-device", device + ",help"],
            capture_output=True,
            text=True,
            timeout=5,
        )
    except (OSError, subprocess.TimeoutExpired):
        return False
    return features.returncode == 0 and all(prop in features.stdout for prop in properties)


def supports_hotplug_memory(qemu, kernel):
    modules = kernel.parent.parent / "lib" / "modules"
    drivers = ("kernel/drivers/virtio/virtio_mem.ko", "kernel/drivers/virtio/virtio_pci.ko")
    try:
        for release in modules.iterdir():
            manifest = release / "modules.builtin"
            builtins = manifest.read_text().splitlines() if manifest.is_file() else ()
            if all(driver in builtins or any(release.glob(driver + "*")) for driver in drivers):
                break
        else:
            return False
    except OSError:
        return False
    return qemu_device_properties(
        qemu, "virtio-mem-pci", "dynamic-memslots=", "unplugged-inaccessible="
    )


def qemu_binary(request):
    if request.get("gpuBackend") == "nvidia" and not request.get("provision"):
        return str(Path(request["gpuRuntime"]) / "qemu/bin/qemu-system-x86_64")
    return shutil.which("qemu-system-x86_64", path=SYSTEM_PATH)


def virtme_arguments(runtime, kernel, invocation, request):
    addresses = gpu_devices(request)
    if request.get("provision"):
        addresses = []
    if addresses:
        # Configuration data is never accepted as arbitrary QEMU options.
        if (
            not isinstance(addresses, list)
            or len(addresses) > 16
            or any(
                not isinstance(address, str)
                or not re.fullmatch(
                    r"[0-9a-f]{4}:[0-9a-f]{2}:[01][0-9a-f]\.[0-7]", address
                )
                for address in addresses
            )
        ):
            raise RuntimeError("invalid GPU PCI addresses")
    nvidia = request.get("gpuBackend") == "nvidia" and not request.get("provision")
    qemu = qemu_binary(request)
    hotplug = request.get("memoryMode") == "hotplug"
    transport = "pci" if hotplug else "device"
    ram = str(request.get("memoryMiB", DEFAULT_RAM // MIB)) + "M"
    if hotplug:
        # Virtme appends M to the option when it is not a simple size.
        ram = f"{DEFAULT_RAM // MIB}M,slots=1,maxmem={request['memoryMiB']}"
    arguments = [
        "virtme-run",
        "--arch",
        "x86_64" if hotplug else "microvm",
        "--qemu-bin",
        qemu,
        "--kimg",
        str(kernel),
        "--mods",
        "use",
        "--force-9p",
        "--force-initramfs",
        "--no-virtme-ng-init",
        "--show-boot-console",
        "--kopt",
        "loglevel=4",
        "--busybox",
        str(runtime / "busybox"),
        "--memory",
        ram,
        "--cpus",
        str(request.get("vcpus", 2)),
        "--rwdir",
        "/run/zentrale-workspace=" + str(invocation / "workspace"),
        "--rwdir",
        "/run/zentrale-temporary=" + str(invocation / "temporary"),
        "--rwdir",
        "/run/zentrale-control=" + str(invocation),
        "--script-sh",
        "/usr/bin/python3 -I /run/zentrale-control/guest.py",
    ]
    if kernel.parent.parent != Path("/"):
        arguments.extend(
            ["--rodir", "/run/zentrale-kernel=" + str(kernel.parent.parent)]
        )
    if nvidia:
        arguments.extend(
            [
                "--rodir",
                "/run/zentrale-nvidia=" + str(Path(request["gpuRuntime"]) / "guest"),
            ]
        )
    for index, entry in enumerate(request.get("storage") or []):
        arguments.extend(
            [
                "--rwdir",
                "/run/zentrale-storage-"
                + str(index)
                + "="
                + str(invocation / ("storage-" + str(index))),
            ]
        )
    if request.get("buildImage"):
        arguments.extend(["--rodir", "/run/zentrale-worker=" + request["workerDirectory"]])
    if request.get("editorDirectory"):
        arguments.extend(["--rodir", "/run/zentrale-editor=" + request["editorDirectory"]])
    if request.get("chatImage"):
        if request.get("network") and not (request.get("gateway") or request.get("editorSocket")):
            arguments.extend(["--net", "user"])
    elif (not request.get("provision") or request.get("prepareTools")) and not request.get("editorPort"):
        arguments.extend(["--net", "user"])
    # Order 2 covers 16 KiB blocks, including fragmented free memory that
    # Linux's default 2 MiB reporting granularity can leave resident in QEMU.
    free_page_reporting = (
        not request.get("provision") and not addresses and supports_free_page_reporting(qemu)
    )
    if free_page_reporting:
        arguments.extend(["--kopt", "page_reporting.page_reporting_order=2"])
    if hotplug:
        arguments.extend(["--kopt", "memhp_default_state=online_movable"])
    arguments.extend(
        [
            "--qemu-opts",
            "-drive",
            "file="
            + str(invocation / "root.qcow2")
            + ",if=none,id=fedora,format="
            + ("raw,readonly=on" if request.get("chatImage") else request.get("diskFormat", "qcow2")),
            "-device",
            "virtio-blk-" + transport + ",drive=fedora",
        ]
    )
    if request.get("gateway") or request.get("editorSocket"):
        network = "user,id=zentrale"
        if request.get("gateway"):
            network += ",restrict=on,ipv6=off"

        def forward(port, path):
            relay = shlex.join([
                "/usr/bin/python3", "-BsE", request["gatewayRelay"], path,
            ]).replace(",", ",,")
            return f",guestfwd=tcp:10.0.2.100:{port}-cmd:" + relay

        if request.get("gateway"):
            network += forward(1080, request["gatewayProxy"])
        if request.get("editorSocket"):
            network += forward(9842, request["editorSocket"])
        arguments.extend([
            "-netdev", network, "-device", "virtio-net-" + transport + ",netdev=zentrale",
        ])
    elif request.get("chatImage") and not request.get("network"):
        arguments.extend(["-nic", "none"])
    elif not request.get("chatImage") and request.get("editorPort"):
        # Only loopback is reachable on the SSH host. The guest relay also
        # authenticates every stream before exposing its private VS Code socket.
        arguments.extend(
            [
                "-netdev",
                "user,id=zentrale,hostfwd=tcp:127.0.0.1:"
                + str(request["editorPort"])
                + "-:9842",
                "-device",
                "virtio-net-" + transport + ",netdev=zentrale",
            ]
        )
    if hotplug:
        arguments.extend([
            "-machine", "q35,accel=kvm", "-nodefaults", "-no-user-config",
            "-object", f"memory-backend-ram,id=zentrale-ram,size={request['memoryMiB'] - DEFAULT_RAM // MIB}M",
            "-device", f"virtio-mem-pci,id={HOTPLUG_DEVICE},memdev=zentrale-ram,"
            f"block-size={HOTPLUG_BLOCK // MIB}M,dynamic-memslots=on,unplugged-inaccessible=on,requested-size=0",
        ])
    elif addresses or nvidia:
        arguments.extend(
            [
                "-machine",
                "microvm,accel=kvm,pcie=on,acpi=on",
                "-nodefaults",
                "-no-user-config",
            ]
        )
    if nvidia:
        arguments.extend(
            [
                "-device",
                "virtio-nvgpu-pci-non-transitional,id=zentrale-nvidia",
                "-device",
                "nvkvm-gpu,addr=0x1e",
            ]
        )

    slots = {}
    for address in sorted(addresses):
        slot, function = address.rsplit(".", 1)
        if slot not in slots:
            port = "zentrale-gpu-" + str(len(slots))
            slots[slot] = port
            arguments.extend(
                ["-device", "pcie-root-port,id=" + port + ",chassis=" + str(len(slots))]
            )
        option = (
            "vfio-pci,host=" + address + ",bus=" + slots[slot] + ",addr=0x0." + function
        )
        if function == "0":
            option += ",multifunction=on"
        arguments.extend(["-device", option])
    # Demand allocation with free-page reporting leaves the full memory limit
    # available to the guest. VFIO passthrough pins the guest's system RAM.
    if free_page_reporting:
        arguments.extend(["-device", "virtio-balloon-" + transport + ",free-page-reporting=on"])
    if request.get("memorySocket"):
        arguments.extend(["-qmp", "unix:" + request["memorySocket"] + ",server=on,wait=off"])
    if request.get("memorySocket") or request.get("cpuLimitSeconds") is not None:
        arguments.extend(["-pidfile", str(invocation / "qemu.pid")])
    return arguments


def execute_vm(runtime, kernel, invocation):
    request = json.loads((invocation / "request.json").read_text(encoding="utf-8"))
    sys.path.insert(0, str(runtime))
    os.environ["PATH"] = SYSTEM_PATH
    home_root = invocation if os.environ.get("ZENTRALE_PRIVATE_BASE_CACHE") else runtime.parent
    os.environ["HOME"] = str(private_directory(home_root / "tool-home"))
    os.environ.pop("PYTHONPATH", None)
    # A host login shell must not disable the forwarding helper's safeguards.
    for name in list(os.environ):
        if name.startswith("NVKVM_"):
            os.environ.pop(name)
    if request.get("gpuBackend") == "nvidia" and not request.get("provision"):
        os.environ["NVKVM_ISOLATE_MODE"] = "auto"

    # The wheel's QEMU path forks once and then execs. Keep the dependency
    # unmodified while ensuring that this child dies with its trusted runner.
    original_fork = os.fork

    def guarded_fork():
        parent = os.getpid()
        child = original_fork()
        if child == 0:
            guard_parent(parent)
        return child

    os.fork = guarded_fork
    from virtme import resources

    # Keep the pinned dependency unchanged and provide our own small PID 1.
    # A general-purpose host udev is neither needed nor started in this guest.
    resources.find_guest_tools = lambda: str(invocation)
    from virtme.commands.run import main as virtme_main

    sys.argv = virtme_arguments(runtime, kernel, invocation, request)
    return virtme_main()


def atomic_json(filename, value):
    temporary = filename.with_name(filename.name + "." + secrets.token_hex(8) + ".new")
    try:
        temporary.write_text(json.dumps(value), encoding="utf-8")
        os.replace(temporary, filename)
    except OSError as error:
        temporary.unlink(missing_ok=True)
        raise OSError(error.errno, error.strerror, str(filename)) from error


def process_reference(pid=None):
    pid = os.getpid() if pid is None else int(pid)
    fields = Path("/proc", str(pid), "stat").read_text().rsplit(") ", 1)[1].split()
    return {"pid": pid, "started": fields[19], "state": fields[0]}


def alive(reference):
    try:
        expected = json.loads(reference)
        if (
            not isinstance(expected, dict)
            or "pid" not in expected
            or "started" not in expected
        ):
            return False
        pid = expected["pid"]
        actual = process_reference(pid)
        return actual["state"] not in ("Z", "X") and (
            expected["started"] == actual["started"]
        )
    except (ValueError, ProcessLookupError, FileNotFoundError):
        return False


def install_fedora(cache, artifact):
    """Verify the official rootfs without unpacking or executing it on the host."""
    destination = cache / ("fedora-" + artifact["sha256"] + ".tar.gz")
    if destination.is_file():
        return destination
    temporary = destination.with_suffix(".download")
    digest = hashlib.sha256()
    size = 0
    try:
        with (
            urllib.request.urlopen(artifact["url"], timeout=60) as response,
            temporary.open("wb") as output,
        ):
            while block := response.read(1024 * 1024):
                size += len(block)
                if size > 128 * 1024 * 1024:
                    raise RuntimeError("Fedora rootfs exceeds its download limit")
                digest.update(block)
                output.write(block)
        if digest.hexdigest() != artifact["sha256"]:
            raise RuntimeError("Fedora rootfs failed SHA-256 verification")
        os.replace(temporary, destination)
    finally:
        temporary.unlink(missing_ok=True)
    return destination


def prepare_control(directory, configuration, runtime, request):
    private_directory(directory)
    if (limit := pool_cpu_limit(configuration)) is not None:
        request["cpuLimitSeconds"] = limit
    atomic_json(directory / "request.json", request)
    (directory / "guest.py").write_text(configuration["guest"], encoding="utf-8")
    (directory / "streams.py").write_text(configuration["streams"], encoding="utf-8")
    (directory / "terminal.py").write_text(configuration["terminal"], encoding="utf-8")
    if "network" in configuration:
        (directory / "network.py").write_text(configuration["network"], encoding="utf-8")
    if request.get("editorDirectory"):
        (directory / "editor-bridge.py").write_text(configuration["editor_bridge"], encoding="utf-8")
    if "nvidia" in configuration:
        (directory / "nvidia.py").write_text(configuration["nvidia"], encoding="utf-8")
    entry = directory / "virtme-init"
    entry.write_text(configuration["init"], encoding="utf-8")
    entry.chmod(0o700)
    if os.environ.get("ZENTRALE_PRIVATE_BASE_CACHE"):
        # The clean installer cache and the private control tmpfs are separate mounts.
        shutil.copy2(runtime / "busybox", directory / "busybox")
    else:
        os.link(runtime / "busybox", directory / "busybox")
    for name, source in [
        ("workspace", request["workspace"]),
        ("temporary", request["temporaryDirectory"]),
    ]:
        (directory / name).symlink_to(source, target_is_directory=True)
    for index, entry in enumerate(request.get("storage") or []):
        (directory / ("storage-" + str(index))).symlink_to(
            entry["hostPath"], target_is_directory=True
        )

    private_directory(directory / "requests")
    private_directory(directory / "retired")


def launch_vm(runtime, kernel, control):
    parent = os.getpid()
    child = os.fork()
    if child == 0:
        guard_parent(parent)
        os.setsid()
        try:
            status = execute_vm(runtime, kernel, control)
        except BaseException as error:
            print("MicroVM failed: " + str(error), file=sys.stderr, flush=True)
            status = 125
        os._exit(status)
    return child


def reap_vm_group(group):
    try:
        os.killpg(group, signal.SIGKILL)
    except ProcessLookupError:
        pass
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        try:
            pid, _ = os.waitpid(-group, os.WNOHANG)
        except ChildProcessError:
            return
        if not pid:
            time.sleep(0.05)
    raise RuntimeError("MicroVM processes did not exit; its disk was retained")


def terminate_vm(child, control):
    (control / "stop").touch()
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        if os.waitpid(child, os.WNOHANG)[0]:
            # virtme may exit before QEMU or its GPU helpers. They belong to
            # this private session's process group and must not outlive it.
            reap_vm_group(child)
            return
        time.sleep(0.05)
    reap_vm_group(child)


def fedora_base_path(cache, artifact, prepare_tools=False):
    profile = "-local-tools" if prepare_tools else ""
    return cache / ("fedora-" + artifact["sha256"] + profile + ".raw")


def chat_image_path(cache, artifact, config):
    digest = hashlib.sha256(artifact["sha256"].encode())
    digest.update(config["buildImage"].encode())
    for name in ("zentrale", "goose"):
        with (Path(config["workerDirectory"]) / name).open("rb") as binary:
            content = hashlib.sha256()
            for chunk in iter(lambda: binary.read(1024 * 1024), b""):
                content.update(chunk)
            digest.update(content.digest())
    return cache / ("agent-" + digest.hexdigest() + ".squashfs")


def provision_base(cache, configuration, runtime, kernel, prepare_tools=False):
    artifact = configuration["release"]["fedora"]
    image = configuration.get("buildImage")
    base = chat_image_path(cache, artifact, configuration) if image else fedora_base_path(cache, artifact, prepare_tools)
    # setup.lock serializes lookup, build and atomic replacement. A running
    # QEMU holds the previous inode open, so a refresh cannot change its disk.
    if base.is_file() and not base.is_symlink():
        if not image or 0 <= time.time() - base.stat().st_mtime < CHAT_IMAGE_LIFETIME:
            return base
    archive = install_fedora(cache, artifact)

    prefix = "fedora-tools-build-" if prepare_tools else "fedora-build-"
    if image:
        prefix = "agent-build-"
    if prepare_tools:
        # The caller holds the build lock. Reclaim partial disks if the
        # server lost power or was stopped while warming the template.
        for unfinished in cache.glob(prefix + "*"):
            if unfinished.is_dir() and not unfinished.is_symlink():
                shutil.rmtree(unfinished)
    with tempfile.TemporaryDirectory(prefix=prefix, dir=cache) as temporary:
        control = Path(temporary)
        scratch = control / "scratch"
        scratch.mkdir()
        request = {
            "workspace": str(scratch),
            "temporaryDirectory": str(scratch),
            "provision": True,
            "diskFormat": "raw",
        }
        if prepare_tools:
            request.update(
                prepareTools=True,
                uid=os.getuid(),
                gid=os.getgid(),
                standardTools=configuration["release"].get("tools", {}),
                csvkitRequirements=configuration["release"].get("csvkitRequirements", []),
            )
        if image:
            request.update(buildImage=image, workerDirectory=configuration["workerDirectory"])
        prepare_control(control, configuration, runtime, request)
        # The guest resolves symlinks in its own filesystem. Put the archive
        # inside the 9p export without copying it on the host's tmpfs.
        os.link(archive, control / "rootfs.tar.gz")
        disk = control / "root.qcow2"
        subprocess.run(
            [
                shutil.which("qemu-img", path=SYSTEM_PATH),
                "create",
                "-q",
                "-f",
                "raw",
                str(disk),
                "8G",
            ],
            check=True,
        )

        with (control / "boot.log").open("w") as log:
            parent = os.getpid()
            child = os.fork()
            if child == 0:
                guard_parent(parent)
                os.setsid()  # Bound timeout cleanup to this bootstrap VM.
                os.dup2(log.fileno(), 1)
                os.dup2(log.fileno(), 2)
                try:
                    status = execute_vm(runtime, kernel, control) or 0
                except BaseException:
                    traceback.print_exc()
                    status = 125
                sys.stdout.flush()
                sys.stderr.flush()
                os._exit(status)
            cpu = QemuCPUTime(control, child, request)
            deadline = time.monotonic() + (300 if prepare_tools else 90)
            try:
                while time.monotonic() < deadline:
                    finished, status = os.waitpid(child, os.WNOHANG)
                    if finished:
                        child = None
                        if (
                            os.waitstatus_to_exitcode(status) != 0
                            or not (control / "provisioned").exists()
                        ):
                            raise bootstrap_failure(
                                cache,
                                control,
                                "Fedora initialization failed",
                                os.waitstatus_to_exitcode(status),
                            )
                        if image:
                            disk = scratch / "agent.squashfs"
                            if disk.is_symlink() or not disk.is_file():
                                raise RuntimeError("Missing chat image")
                            disk.chmod(0o400)
                            os.utime(disk, None)
                        os.replace(disk, base)
                        (cache / "fedora-bootstrap-failure.json").unlink(
                            missing_ok=True
                        )
                        return base
                    if cpu.exhausted():
                        raise CPUTimeLimit()
                    time.sleep(0.1)
                raise bootstrap_failure(
                    cache, control, "Fedora initialization timed out"
                )
            finally:
                if child is not None:
                    terminate_vm(child, control)


def bootstrap_failure(cache, control, message, exit_code=None):
    with (control / "boot.log").open("rb") as source:
        source.seek(0, os.SEEK_END)
        source.seek(max(0, source.tell() - 10000))
        logs = source.read().decode("utf-8", errors="replace").strip()
    diagnostic = {"error": message, "exit": exit_code, "log": logs}
    atomic_json(cache / "fedora-bootstrap-failure.json", diagnostic)
    status = " (exit " + str(exit_code) + ")" if exit_code is not None else ""
    return RuntimeError(
        message + status + "\n" + (logs or "No guest boot output was captured.")
    )


def ensure_ready(cache, configuration, kernel, base_required=True):
    with (cache / "setup.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        source_release, host_kernel = configuration["release"], kernel
        for attempt in range(2):
            configuration["release"] = resolve_alpine_release(
                cache, source_release, refresh=bool(attempt)
            )
            kernel = host_kernel
            try:
                if kernel is None:
                    kernel = install_kernel(cache, configuration["release"]["kernel"])
                    if configuration.get("gpu") or configuration.get("gpuDevices"):
                        check_guest_kernel_modules(
                            kernel.parent.parent,
                            configuration["release"]["kernel"]["version"],
                            pci=True,
                        )
                runtime = install_runtime(cache, configuration["release"])
                if configuration.get("gpuBackend") == "nvidia":
                    kernel, configuration["gpuRuntime"] = nvidia_helpers(configuration)[
                        "prepare"
                    ](
                        cache,
                        configuration["release"],
                        kernel,
                        configuration["gpuInventory"],
                        download,
                        install_kernel,
                    )
                break
            except AlpinePackageUnavailable:
                if attempt or "alpine" not in source_release:
                    raise
                # A mirror may replace packages between index lookup and fetch.
                # Refresh the complete snapshot so kernel and headers stay paired.
        base = None
        if base_required:
            if configuration.get("buildImage"):
                base = provision_base(cache, configuration, runtime, kernel, prepare_tools=True)
            elif os.environ.get("ZENTRALE_LOCAL_VM_ROOT"):
                prepared = fedora_base_path(cache, configuration["release"]["fedora"], True)
                if prepared.is_file():
                    base = prepared
            if base is None:
                base = provision_base(cache, configuration, runtime, kernel)
    return runtime, base, kernel


def scope_directory(cache, execution, allow_rebind=False):
    agent, project = execution.get("agentId", ""), execution.get("projectId", "")
    if not all(
        isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9_.-]{1,80}", value)
        for value in (agent, project)
    ):
        raise RuntimeError("MicroVM requires an agent and project identity")
    identity = {
        "agentId": agent,
        "projectId": project,
        "workspace": execution["workspace"],
        "temporaryDirectory": execution["temporaryDirectory"],
    }

    installation = execution.get("installationId", "")
    if agent.startswith("project-"):
        if not re.fullmatch(r"[a-f0-9]{32}", installation):
            raise RuntimeError("Project VM requires its Zentrale installation identity")
        group = "projects"
        key = hashlib.sha256((installation + "\0" + project).encode()).hexdigest()
        identity["installationId"] = installation
    else:
        # Retain access to legacy disks for explicit cleanup. Never overwrite
        # or delete an old conversation disk while adopting project sharing.
        group = "agents"
        key = hashlib.sha256((project + "\0" + agent).encode()).hexdigest()
    # Keep the old scope's lock as the lifecycle lock across the transition.
    # Session files can change locations after the last old supervisor stops.
    caches = runtime_caches()
    if cache in caches:
        for candidate in caches:
            old_scope = candidate / group / key
            if old_scope.exists() or old_scope.is_symlink():
                private_directory(candidate, create=False)
                cache = candidate
                break
    scopes = private_directory(cache / group)
    scope = private_directory(scopes / key)
    metadata = scope / "identity.json"
    with (scope / "identity.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if metadata.exists():
            previous = json.loads(metadata.read_text())
            if previous != identity and not allow_rebind:
                raise RuntimeError(
                    "MicroVM workspace changed; reset the environment before reassigning its directory"
                )
        if not metadata.exists():
            atomic_json(metadata, identity)
    return scope


def session_scope(scope, *, create=False):
    caches = runtime_caches()
    if len(caches) != 2 or scope.parent.parent != caches[0]:
        return scope

    legacy, disk = caches
    target = disk / scope.parent.name / scope.name
    old_session = scope / "session"
    new_session = target / "session"
    if old_session.is_dir():
        if new_session.exists():
            raise RuntimeError("MicroVM has two session directories; both were retained")
        return scope
    if target.exists() or target.is_symlink():
        for directory in (disk, target.parent, target):
            private_directory(directory, create=False)
    elif not create or not offload_available(legacy.parent, disk.parent):
        return scope
    else:
        for directory in (disk, target.parent, target):
            private_directory(directory)
    # Preserve the scope identity if a reboot clears its old tmpfs lock.
    if create and not (target / "identity.json").exists():
        atomic_json(target / "identity.json", json.loads((scope / "identity.json").read_text()))
    return target


def stop_session(scope):
    control = session_scope(scope) / "session"
    if not control.is_dir():
        return
    (control / "stop").touch()
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        try:
            pid = (control / "supervisor.pid").read_text()
        except FileNotFoundError:
            break
        if not alive(pid) or (control / "stopped").exists():
            break
        time.sleep(0.1)
    else:
        raise RuntimeError("MicroVM did not stop; its disk was retained")
    shutil.rmtree(control)


class DaemonLease:
    def __init__(self, filename):
        self.path = Path(filename)
        self.stamp = None
        self.last_contact = time.monotonic()

    def active(self):
        try:
            stamp = self.path.stat().st_mtime_ns
        except FileNotFoundError:
            return False
        now = time.monotonic()
        if stamp != self.stamp:
            self.stamp, self.last_contact = stamp, now
        # A wall-clock correction must neither prolong nor prematurely expire
        # a VM's lease. Only observed daemon contact renews the monotonic timer.
        return now - self.last_contact < 15 * 60


def record_session_failure(control, failure):
    atomic_json(control / "failure.json", failure)
    if (control / "ready.json").is_file():
        # The next boot replaces the session directory, while the scope and
        # its disk survive. Retain the evidence of an unexpected runtime exit.
        atomic_json(control.parent / "runtime-failure.json", {
            **failure, "time": time.time(), "output": boot_log_tail(control),
        })


def supervise_invocations(control):
    retired = control / "retired"
    for job in (control / "requests").iterdir():
        try:
            if (job / "reclaimable").exists():
                # Remove the mailbox name before deleting its contents. A late
                # writer to its old name can no longer recreate a file there.
                job.rename(retired / job.name)
            elif (
                not (job / "acknowledged").exists()
                and (job / "started").exists()
                and not alive((job / "client.pid").read_text())
            ):
                (job / "cancel").touch()
                (job / "acknowledged").touch()
            elif not (job / "started").exists() and time.time() - job.stat().st_mtime > 3600:
                job.rename(retired / job.name)
        except FileNotFoundError:
            pass  # An older guest may still remove an acknowledged mailbox.
    for job in retired.iterdir():
        try:
            shutil.rmtree(job)
        except OSError:
            pass  # A late writer may still be finishing. Try again next pass.


def supervise(runtime, kernel, control, leases=(), private_lease=None):
    """Own QEMU independently of individual SSH tool sessions."""
    os.setsid()
    null = os.open("/dev/null", os.O_RDONLY)
    os.dup2(null, 0)
    os.close(null)
    with (control / "boot.log").open("w") as log:
        os.dup2(log.fileno(), 1)
        os.dup2(log.fileno(), 2)

    # A detached owner must not retain the staging SSH descriptors or its
    # parent's flock. Otherwise the next action would wait on our own lock.
    for entry in Path("/proc/self/fd").iterdir():
        descriptor = int(entry.name)
        if descriptor > 2 and descriptor not in leases:
            try:
                os.close(descriptor)
            except OSError:
                pass
    # When virtme exits, adopt its QEMU child so a retry waits for QEMU itself
    # to release the disk lock before reusing the image.
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.prctl(36, 1, 0, 0, 0) != 0:  # PR_SET_CHILD_SUBREAPER
        raise OSError(ctypes.get_errno(), "cannot supervise MicroVM descendants")
    (control / "supervisor.pid").write_text(json.dumps(process_reference()))
    request = json.loads((control / "request.json").read_text())
    child = launch_vm(runtime, kernel, control)
    cpu = QemuCPUTime(control, child, request)
    memory = None
    if request.get("memorySocket"):
        monitor_socket = Path(request["memorySocket"])
        memory = MemoryController(
            control, monitor_socket.parent, monitor_socket.stem, request["memoryMiB"] * MIB, child,
            hotplug=request.get("memoryMode") == "hotplug",
        )
    started = time.monotonic()
    lease = os.environ.get("ZENTRALE_DAEMON_LEASE")
    daemon_lease = DaemonLease(lease) if lease else None
    try:
        while True:
            finished, status = os.waitpid(child, os.WNOHANG)
            if finished:
                group = child
                child = None
                reap_vm_group(group)
                if not (control / "stop").exists():
                    record_session_failure(control, {
                        "error": "MicroVM stopped unexpectedly",
                        "exit": os.waitstatus_to_exitcode(status),
                    })
                return
            if cpu.exhausted():
                # Refuse further stages until ordinary idle cleanup retires
                # this session. A CPU stop is never a VM recovery request.
                (control / "cpu-limit").touch()
                record_session_failure(control, {"error": CPU_LIMIT_MESSAGE, "reason": "cpu_limit"})
                return
            # A private guest must also stop if its owning session directory
            # disappeared during a cancelled boot or an interrupted stop.
            owner = os.environ.get("ZENTRALE_PRIVATE_OWNER")
            if owner and (not control.is_dir() or not alive(owner)):
                break
            if private_lease and (not private_lease[0].is_file() or not alive(private_lease[1])):
                break
            supervise_invocations(control)
            if (control / "stop").exists():
                return
            if daemon_lease is not None and not daemon_lease.active():
                return  # Stop this VM, preserving its persistent disk.
            if memory is not None:
                try:
                    memory.sample()
                except (OSError, ValueError, KeyError) as error:
                    # QEMU may still be booting or busy. Retry the short,
                    # independent QMP connection on the next memory sample.
                    memory.sample_error = str(error)[:512]
            failure = boot_timeout(control, time.monotonic() - started, memory)
            if failure is not None:
                atomic_json(control / "failure.json", failure)
                return
            time.sleep(0.1)
    except Exception as error:
        traceback.print_exc()
        record_session_failure(control, {"error": str(error), "reason": "supervisor_error"})
    finally:
        if child is not None:
            terminate_vm(child, control)
        if memory is not None:
            memory.close()
        for descriptor in leases:
            os.close(descriptor)
        (control / "stopped").touch()


def boot_timeout(control, elapsed, memory=None):
    if (control / "ready.json").exists():
        return None
    if elapsed > STARTUP_TIMEOUT:
        return {"error": "Fedora guest startup timed out", "reason": "startup_timeout"}
    if elapsed > KERNEL_BOOT_TIMEOUT and not (control / "startup-phase").exists():
        return {
            "error": f"Guest kernel did not reach initialization within {KERNEL_BOOT_TIMEOUT} seconds",
            "reason": "kernel_boot_timeout",
        }
    if memory is not None:
        return memory.admission_failure()
    return None


def session_identity(configuration, execution, vcpus):
    addresses = gpu_devices(configuration)
    return hashlib.sha256(
        json.dumps(
            {
                "runner": configuration["runnerHash"],
                "vcpus": vcpus,
                "gpuDevices": addresses,
                "gpu": bool(configuration.get("gpu")),
                "gpuInventory": configuration.get("gpuInventory"),
                "storage": execution.get("storage") or [],
            },
            sort_keys=True,
        ).encode()
    ).hexdigest()


def guest_responding(control, timeout=5, check_workspace=False):
    # Guest and host wall clocks need not agree. Ask the actual dispatcher and
    # bound the wait using the host's monotonic clock. An older dispatcher can
    # still prove progress by changing its heartbeat during that interval.
    if not (control / "ready.json").is_file():
        return False
    nonce = secrets.token_hex(16)
    request = {"nonce": nonce}
    if check_workspace:
        try:
            proof = json.loads((control / "ready.json").read_text())
        except (FileNotFoundError, ValueError):
            return False
        # Keep active VMs from before the feature upgrade usable.
        check_workspace = proof.get("workspaceHealth") is True
        if check_workspace:
            request["checkWorkspace"] = True
    atomic_json(control / "health.request", request)
    try:
        initial = (control / "heartbeat").stat().st_mtime_ns
    except FileNotFoundError:
        initial = None
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            response = json.loads((control / "health.response").read_text())
            if response.get("nonce") == nonce and (
                not check_workspace or response.get("workspace") is True
            ):
                return True
        except (FileNotFoundError, ValueError):
            pass
        try:
            if not check_workspace and (control / "heartbeat").stat().st_mtime_ns != initial:
                return True
        except FileNotFoundError:
            pass
        time.sleep(0.05)
    return False


def compatible_session(control, configuration, execution):
    try:
        previous = json.loads((control / "request.json").read_text())
        devices = gpu_devices(configuration)
        return (
            previous.get("controlProtocol", 1) == CONTROL_PROTOCOL
            and (previous.get("gpuDevices") or []) == devices
            and bool(previous.get("gpu")) == bool(configuration.get("gpu"))
            and bool(previous.get("chatImage")) == bool(configuration.get("buildImage"))
            and previous.get("gpuBackend") == configuration.get("gpuBackend")
            and previous.get("gpuInventory") == configuration.get("gpuInventory")
            and (previous.get("storage") or []) == (execution.get("storage") or [])
        )
    except (FileNotFoundError, ValueError):
        return False


def active_invocations(control):
    if not (control / "requests").is_dir():
        return False
    for job in (control / "requests").iterdir():
        try:
            if (
                (job / "started").exists()
                and not (job / "status").exists()
                and not (job / "cancel").exists()
                and alive((job / "client.pid").read_text())
            ):
                return True
            # Stage returns the mailbox before its host-side reader installs
            # client.pid. A second action must not replace that generation in
            # the interval between stage and run.
            if (
                not (job / "started").exists()
                and (job / "request.json").is_file()
                and time.time() - job.stat().st_mtime < 30
            ):
                return True
        except FileNotFoundError:
            pass
    return False


def available_vcpus():
    affinity = getattr(os, "sched_getaffinity", None)
    available = len(affinity(0)) if affinity else (os.cpu_count() or 1)
    return min(available, MAX_MICROVM_CPUS)


def nested_amd_kvm(cpuinfo=Path("/proc/cpuinfo")):
    try:
        first_cpu = cpuinfo.read_text().split("\n\n", 1)[0]
    except OSError:
        return False
    fields = dict(line.split(":", 1) for line in first_cpu.splitlines() if ":" in line)
    fields = {name.strip(): value.strip() for name, value in fields.items()}
    flags = fields.get("flags", "").split()
    return fields.get("vendor_id") == "AuthenticAMD" and {"hypervisor", "svm"}.issubset(flags)


def supervisor_running(control):
    try:
        return not (control / "stopped").exists() and alive(
            (control / "supervisor.pid").read_text()
        )
    except FileNotFoundError:
        return False


def offloaded_disk(scope):
    return disk_cache_directory() / (scope.parent.name + "-" + scope.name + ".qcow2")


def prepare_scope_disk(scope, base):
    local = scope / "root.qcow2"
    external = offloaded_disk(scope)
    image_tool = shutil.which("qemu-img", path=SYSTEM_PATH)
    if not external.exists() and not external.is_symlink() and not offload_available(scope, external.parent.parent):
        if not local.exists():
            run_storage_command(
                [image_tool, "create", "-q", "-f", "qcow2", "-F", "raw",
                 "-b", str(base), str(local)],
                destination=local,
            )
        return local

    private_directory(external.parent)
    if external.is_symlink() or (external.exists() and not external.is_file()):
        raise RuntimeError("MicroVM disk cache contains an invalid disk file: " + str(external))
    if external.exists() and not local.exists():
        return external

    # Only called with the scope locked and its previous supervisor stopped.
    # A standalone qcow2 file also survives loss of the tmpfs backing image.
    source, source_format = (local, "qcow2") if local.exists() else (base, "raw")
    temporary = external.with_suffix(".partial")
    temporary.unlink(missing_ok=True)
    try:
        run_storage_command(
            [image_tool, "convert", "-q", "-f", source_format, "-O", "qcow2",
             str(source), str(temporary)],
            destination=temporary,
        )
        temporary.chmod(0o600)
        with temporary.open("rb") as image:
            os.fsync(image.fileno())
        os.replace(temporary, external)
        directory = os.open(external.parent, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
        # Until this unlink succeeds the original is authoritative.
        local.unlink(missing_ok=True)
    finally:
        temporary.unlink(missing_ok=True)
    return external


def ensure_session(scope, configuration, kernel, execution):
    control = session_scope(scope) / "session"
    addresses = gpu_devices(configuration)
    vcpus = available_vcpus()
    identity = session_identity(configuration, execution, vcpus)
    if control.is_dir():
        check_cpu_stop(control)
        compatible = compatible_session(control, configuration, execution)
        check_workspace = execution.get("checkWorkspace") is True
        try:
            responsive = supervisor_running(control) and guest_responding(
                control, check_workspace=check_workspace
            )
            if not responsive and supervisor_running(control):
                # A slow control filesystem can delay a heartbeat while jobs still run.
                responsive = guest_responding(control, timeout=10, check_workspace=check_workspace)
        except OSError as error:
            caches = runtime_caches()
            if (error.errno in (errno.ENOSPC, errno.EDQUOT) and len(caches) == 2
                    and control.is_relative_to(caches[0]) and not active_invocations(control)
                    and offload_available(caches[0].parent, caches[1].parent)):
                # Let the harness check editors, terminals and jobs before
                # stopping the old guest. Its next session can use the disk.
                raise RecoveryRequired("storage_full") from error
            raise
        check_cpu_stop(control)
        alive_supervisor = supervisor_running(control)
        active = active_invocations(control)
        same_version = (control / "version").exists() and (
            control / "version"
        ).read_text() == identity
        if alive_supervisor and responsive and compatible:
            # Applying a new implementation or CPU count can wait until work
            # ends. Device, mount and protocol changes have to match now.
            if same_version or active:
                return control
        if alive_supervisor and not responsive:
            # Missing heartbeats cannot authorize killing an active guest.
            # Ask Zentrale to check its own job, terminal and editor state
            # even when no host mailbox is currently visible.
            raise RecoveryRequired("guest_busy" if active else "unresponsive")
        if active:
            raise RecoveryRequired("configuration_changed" if alive_supervisor else "supervisor_stopped")
        stop_session(scope)

    # Keep disk preparation and device reservations ahead of the detached owner.
    # An old VM may still hold the original scratch export open. Relocate only
    # after that session has stopped, and before setup writes to the same tmpfs.
    offload_project_scratch(Path(execution["temporaryDirectory"]))
    runtime_scope = session_scope(scope, create=True)
    runtime_cache = runtime_scope.parent.parent
    # Only the installer may use the common cache. Keep boot hints, session
    # state, the writable overlay and all command mailboxes in private tmpfs.
    base_cache = os.environ.get("ZENTRALE_PRIVATE_BASE_CACHE")
    installer = private_directory(Path(base_cache)) if base_cache else runtime_cache
    runtime, base, kernel = ensure_ready(installer, configuration, kernel)
    disk = base if configuration.get("buildImage") else prepare_scope_disk(scope, base)
    boot_profile = hashlib.sha256(
        json.dumps([configuration["runnerHash"], str(kernel), vcpus]).encode()
    ).hexdigest()
    cpu_hint = runtime_cache / ("boot-cpus-" + boot_profile)
    try:
        prefer_fewer_cpus = 0 <= time.time() - cpu_hint.stat().st_mtime < BOOT_CPU_HINT_TTL
    except OSError:
        prefer_fewer_cpus = False
    boot_cpus = min(vcpus, RETRY_BOOT_CPUS) if prefer_fewer_cpus else vcpus
    try:
        return boot_session(runtime_scope, configuration, runtime, kernel, disk, execution, identity, boot_cpus)
    except StartupFailure as error:
        if error.reason != "kernel_boot_timeout" or boot_cpus <= RETRY_BOOT_CPUS:
            raise

    # The failed guest never reached PID 1 and has no jobs to replay.
    if execution.get("startupProgress"):
        print("ZENTRALE_STARTUP_PHASE vm_retrying_boot", file=sys.stderr, flush=True)
    control = boot_session(
        runtime_scope, configuration, runtime, kernel, disk, execution, identity, RETRY_BOOT_CPUS,
    )
    try:
        cpu_hint.touch()
    except OSError:
        pass  # A hint write must not turn a ready boot into a failure.
    return control


def boot_session(scope, configuration, runtime, kernel, disk, execution, identity, vcpus):
    capacity = DEFAULT_RAM
    mode = ""
    if not gpu_devices(configuration):
        try:
            capacity, _ = memory_budget()
        except (OSError, ValueError, KeyError):
            pass
        qemu = qemu_binary(configuration)
        if capacity // MIB > DEFAULT_RAM // MIB and supports_free_page_reporting(qemu):
            mode = "balloon"
            if (configuration.get("gpuBackend") != "nvidia"
                    and capacity >= DEFAULT_RAM + HOTPLUG_BLOCK
                    and supports_hotplug_memory(qemu, kernel)):
                mode = "hotplug"
    # Balloon-only QEMU starts with the entire ceiling and makes the guest
    # wait for its initial shrink. Keep short chats at the baseline on those
    # hosts. VirtIO-Mem can still grow from the baseline when supported.
    local_short_chat = bool(os.environ.get("ZENTRALE_LOCAL_VM_ROOT"))
    while mode:
        if local_short_chat and mode == "balloon":
            break
        try:
            cpus = vcpus
            if mode == "hotplug" and vcpus > RETRY_BOOT_CPUS and nested_amd_kvm():
                # Start directly with the compatible CPU count on nested AMD
                # hosts, where the multi-CPU kernel can stall before PID 1.
                cpus = RETRY_BOOT_CPUS
            return launch_session(scope, configuration, runtime, kernel, disk, execution, identity, cpus, mode, capacity)
        except StartupFailure as error:
            if error.reason == "hotplug_unavailable" and mode == "hotplug":
                mode = "balloon"
            elif error.reason == "balloon_unavailable":
                break
            else:
                raise
    return launch_session(scope, configuration, runtime, kernel, disk, execution, identity, vcpus)


def launch_session(scope, configuration, runtime, kernel, disk, execution, identity, vcpus, mode="", capacity=DEFAULT_RAM):
    control = scope / "session"
    addresses = gpu_devices(configuration)
    with socket.socket() as reservation:
        reservation.bind(("127.0.0.1", 0))
        editor_port = reservation.getsockname()[1]
    request = dict(
        execution,
        uid=os.getuid(),
        gid=os.getgid(),
        chatImage=bool(configuration.get("buildImage")),
        network=not configuration.get("buildImage") or configuration.get("chatNetwork", False),
        editorPort=None if configuration.get("buildImage") else editor_port,
        controlProtocol=CONTROL_PROTOCOL,
        vcpus=vcpus,
        standardTools=configuration.get("release", {}).get("tools", {}),
        csvkitRequirements=configuration.get("release", {}).get("csvkitRequirements", []),
        gpuDevices=addresses,
        gpu=bool(configuration.get("gpu")),
    )
    # UI observers are invocation-local, never part of a persistent VM request
    # or of the readiness generation/configuration identity.
    request.pop("startupProgress", None)
    request.pop("checkWorkspace", None)
    request.pop("memoryMiB", None)
    request.pop("memorySocket", None)
    request.pop("memoryMode", None)
    if configuration.get("gpuBackend") == "nvidia":
        request.update(
            {
                key: configuration[key]
                for key in ("gpuBackend", "gpuRuntime", "gpuInventory")
            }
        )
    if mode:
        directory = private_directory(scope.parent.parent / "ram")
        if mode == "hotplug":
            capacity = capacity // HOTPLUG_BLOCK * HOTPLUG_BLOCK
        request["memoryMode"] = mode
        request["memoryMiB"] = capacity // MIB
        request["memorySocket"] = str(directory / (secrets.token_hex(12) + ".sock"))
    prepare_control(control, configuration, runtime, request)
    (control / "version").write_text(identity)
    (control / "root.qcow2").symlink_to(disk)

    gpu_leases = []
    if addresses:
        vfio = vfio_helpers(configuration)
        devices = vfio["inspect_devices"](addresses)
        # Existing supervisors still hold these locks in the legacy cache.
        gpu_leases = vfio["reserve_groups"](
            private_directory(Path(os.environ.get("ZENTRALE_PRIVATE_BASE_CACHE") or runtime_caches()[0])),
            devices,
            {"agentId": execution["agentId"], "projectId": execution["projectId"]},
        )
    try:
        child = os.fork()
    except BaseException:
        for descriptor in gpu_leases:
            os.close(descriptor)
        raise
    if child == 0:
        # No parent-death guard here: this owner spans multiple SSH sessions.
        # Its own QEMU children are guarded against supervisor death.
        try:
            # Keep the chat lock while QEMU can still touch its workspace,
            # even if the SSH process has already ended.
            leases = list(gpu_leases)
            if "chatLeaseFD" in configuration:
                leases.append(configuration["chatLeaseFD"])
            private_lease = None
            if configuration.get("privateLeaseOwner"):
                private_lease = Path(configuration["privateLeaseFile"]), configuration["privateLeaseOwner"]
            supervise(runtime, kernel, control, leases, private_lease)
        finally:
            for descriptor in gpu_leases:
                try:
                    os.close(descriptor)
                except OSError:
                    pass
            os._exit(0)
    for descriptor in gpu_leases:
        os.close(descriptor)

    if execution.get("startupProgress"):
        # Only the parent, after a new VM supervisor was actually forked. A
        # healthy reused session returned above and must not claim a VM boot.
        print("ZENTRALE_STARTUP_PHASE vm_starting", file=sys.stderr, flush=True)

    # Accept the new session only after the guest returns its boot proof.
    deadline = time.monotonic() + STARTUP_TIMEOUT + 15
    last_phase = None
    while time.monotonic() < deadline:
        if execution.get("startupProgress"):
            try:
                phase = (control / "startup-phase").read_text(encoding="ascii")
            except FileNotFoundError:
                phase = None
            if phase in GUEST_STARTUP_PHASES and phase != last_phase:
                print("ZENTRALE_STARTUP_PHASE " + phase, file=sys.stderr, flush=True)
                last_phase = phase
        if (control / "ready.json").exists():
            proof = json.loads((control / "ready.json").read_text())
            host_boot = Path("/proc/sys/kernel/random/boot_id").read_text().strip()
            if proof["bootId"] == host_boot or proof["os"] != "fedora":
                raise RuntimeError("MicroVM did not prove a separate Fedora guest")
            return control
        if (control / "failure.json").exists() or (control / "stopped").exists():
            break
        time.sleep(0.1)

    check_cpu_stop(control)
    failure = startup_failure(scope, control)
    stop_session(scope)
    raise failure


def boot_log_tail(control):
    with (control / "boot.log").open("rb") as source:
        source.seek(0, os.SEEK_END)
        source.seek(max(0, source.tell() - 10000))
        return source.read().decode("utf-8", errors="replace")


def startup_failure(scope, control):
    logs = boot_log_tail(control)
    for directory in (control, (control / "root.qcow2").resolve().parent):
        space = os.statvfs(directory)
        if not space.f_bavail or (space.f_files and not space.f_favail):
            return OSError(errno.ENOSPC, os.strerror(errno.ENOSPC), str(directory))
    reason = "startup_failed"
    if (control / "balloon-unavailable").exists():
        reason = "balloon_unavailable"
    if (control / "hotplug-unavailable").exists():
        reason = "hotplug_unavailable"
    for name in ("failure.json", "startup-failure.json"):
        try:
            diagnostic = json.loads((control / name).read_text())
            reported = diagnostic.get("reason")
            if reported in (
                "kernel_boot_timeout",
                "memory_admission_timeout",
                "package_install_timeout",
                "package_install_failed",
                "startup_timeout",
            ):
                reason = reported
                if error := diagnostic.get("error"):
                    logs = error + "\n" + logs
        except (OSError, ValueError, AttributeError):
            pass
    # Session control is disposable; keep the last bounded diagnostic on its
    # private scope so a retry or idle cleanup cannot erase the failure cause.
    atomic_json(scope / "startup-failure.json", {"reason": reason, "output": logs})
    if reason != "startup_failed":
        return StartupFailure(reason, logs)
    return RuntimeError("Fedora MicroVM startup failed\n" + logs)


def stage(cache, execution, configuration, kernel):
    scope = scope_directory(cache, execution)
    with (scope / "lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        control = ensure_session(scope, configuration, kernel, execution)
        invocation = private_directory(control / "requests" / secrets.token_hex(16))
        request = dict(execution)
        command = request.pop("command")
        # The compact chat runner uses its existing SSH mailbox for the PTY.
        # It needs no separate guest-to-host network access for the terminal.
        if request.get("terminalProtocol") and not request.get("protocolIO"):
            proof = json.loads((control / "ready.json").read_text())
            request["terminalStream"] = proof.get("terminalStream") is True
        try:
            (invocation / "command.sh").write_text(command, encoding="utf-8")
            atomic_json(invocation / "request.json", request)
        except OSError:
            shutil.rmtree(invocation)
            raise
    return invocation


def write_all(descriptor, block):
    remaining = memoryview(block)
    while remaining:
        written = os.write(descriptor, remaining)
        if written <= 0:
            raise BrokenPipeError("MicroVM output channel closed")
        remaining = remaining[written:]


def invocation_status(invocation):
    diagnostic = invocation / "stderr"
    if diagnostic.exists():
        with diagnostic.open("rb") as source:
            write_all(2, source.read(8192))
    return int((invocation / "status").read_text())


def acknowledge_invocation(invocation):
    try:
        (invocation / "cancel").touch()
        # PID 1 releases completed mailboxes once the reader acknowledges them.
        (invocation / "acknowledged").touch()
    except FileNotFoundError:
        pass  # Automatic recovery has already removed this old session.


def relay_terminal(connection, streams):
    def copy_input():
        try:
            while block := os.read(0, streams["TERMINAL_CHUNK_BYTES"]):
                connection.sendall(block)
            connection.shutdown(socket.SHUT_WR)
        except OSError:
            try:
                connection.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass  # Output may have already finished and closed the socket.

    threading.Thread(target=copy_input, daemon=True).start()
    while True:
        channel, data = streams["receive_terminal_frame"](connection)
        if channel == 0:
            return data[0]
        write_all(channel, data)


def run_terminal_invocation(invocation, streams):
    key = secrets.token_bytes(32)
    deadline = time.monotonic() + 20
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen(4)
        listener.settimeout(0.25)
        atomic_json(invocation / "terminal.json", {
            "port": listener.getsockname()[1], "key": key.hex(),
        })
        (invocation / "started").touch()
        while time.monotonic() < deadline:
            if (invocation / "status").exists():
                return invocation_status(invocation)
            try:
                connection, _ = listener.accept()
            except socket.timeout:
                continue
            with connection:
                connection.settimeout(1)
                try:
                    streams["authenticate_terminal"](connection, key, host=True)
                except (OSError, EOFError):
                    continue
                listener.close()
                (invocation / "terminal.json").unlink(missing_ok=True)
                connection.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                connection.settimeout(None)
                code = relay_terminal(connection, streams)
                atomic_json(invocation / "status", code)
                return code
    raise TimeoutError("MicroVM terminal stream did not connect")


def run_invocation(invocation, *, read_stdin=True):
    control = invocation.parent.parent
    try:
        supervisor = (control / "supervisor.pid").read_text()
    except FileNotFoundError:
        supervisor = None
    streams = runpy.run_path(str(control / "streams.py"))
    MailboxStream = streams["MailboxStream"]
    request = json.loads((invocation / "request.json").read_text())
    cancelled = lambda: (
        (invocation / "cancel").exists() or (invocation / "status").exists()
    )
    atomic_json(invocation / "client.pid", process_reference())
    if request.get("terminalStream"):
        try:
            result = run_terminal_invocation(invocation, streams)
            check_cpu_stop(control)
            return result
        except EOFError:
            check_cpu_stop(control)
            raise InvocationInterrupted("terminal_stream_closed") from None
        finally:
            acknowledge_invocation(invocation)
    (invocation / "stdin").touch()

    def copy_input():
        if request.get("protocolIO"):
            stream = MailboxStream(invocation, "stdin", cancelled)
            try:
                while block := os.read(0, 65536):
                    stream.write(block)
            except OSError:
                try:
                    (invocation / "cancel").touch()
                except FileNotFoundError:
                    pass
            finally:
                stream.close()
            return
        try:
            with (invocation / "stdin").open("ab", buffering=0) as output:
                size = 0
                while block := os.read(0, 65536):
                    size += len(block)
                    if size > 16 * 1024 * 1024:
                        (invocation / "cancel").touch()
                        break
                    output.write(block)
            (invocation / "stdin.eof").touch()
        except FileNotFoundError:
            pass  # The VM generation and its mailbox have already been removed.

    if read_stdin:
        threading.Thread(target=copy_input, daemon=True).start()
    (invocation / "started").touch()
    streams = {name: MailboxStream(invocation, name) for name in ("stdout", "stderr")}

    def copy_output():
        for name, descriptor in [("stdout", 1), ("stderr", 2)]:
            # Bound each pass so a busy stdout cannot starve stderr or status.
            for _ in range(MailboxStream.QUEUED_CHUNKS):
                block = streams[name].read()
                if not block:
                    break
                write_all(descriptor, block)

    try:
        while True:
            copy_output()
            if (invocation / "status").exists():
                check_cpu_stop(control)
                copy_output()
                # PID 1 can fail before it has created output streams.
                return invocation_status(invocation)
            try:
                current_supervisor = (control / "supervisor.pid").read_text()
            except FileNotFoundError:
                current_supervisor = None
            if (
                (control / "stopped").exists()
                or supervisor is None
                or current_supervisor != supervisor
                or not alive(supervisor)
            ):
                check_cpu_stop(control)
                raise InvocationInterrupted(
                    "generation_replaced"
                    if current_supervisor != supervisor
                    else "supervisor_stopped"
                )
            time.sleep(0.03)
    finally:
        acknowledge_invocation(invocation)


def validate_execution(execution, *, private_root=None):
    if not all(
        Path(execution[key]).is_absolute()
        for key in ("workspace", "temporaryDirectory")
    ):
        raise RuntimeError("MicroVM workspace paths must be absolute")
    temporary = Path(execution["temporaryDirectory"])
    roots = [Path(execution["workspace"]).resolve()]
    roots.extend(
        Path(entry["hostPath"]).resolve() for entry in storage_mounts(execution)
    )
    scratch_root = scratch_backing(temporary).parent.resolve()
    if any(within(root, scratch_root) or within(scratch_root, root) for root in roots):
        raise RuntimeError("MicroVM workspaces cannot expose protected project scratch storage")
    # Only the scratch directory validated for this invocation can refer to
    # the offloaded storage. Keep the logical path in the scope identity.
    roots.append(resolve_project_scratch(temporary).resolve())
    for root in roots:
        # chat.py supplies the validated, swap-free directory it owns for
        # this connection. The rest of /dev/shm remains outside the guest.
        if private_root is not None and within(private_root, root):
            continue
        if str(root) == "/" or any(
            within(Path(directory), root)
            for directory in ("/proc", "/sys", "/dev", "/run")
        ):
            raise RuntimeError(
                "MicroVM workspaces cannot use kernel or control filesystems"
            )
    return cache_directory(roots)


def main():
    action = sys.argv[1]
    configuration = json.loads(sys.argv[2])
    guard_parent(os.getppid())
    if os.environ.get("ZENTRALE_PRIVATE_BASE_CACHE"):
        os.environ["ZENTRALE_PRIVATE_OWNER"] = json.dumps(process_reference(os.getppid()))
    if configuration.get("pool") and os.getpriority(os.PRIO_PROCESS, 0) < 10:
        # Also cover provisioning, standalone runner starts and all future
        # vCPU threads. Never raise an already lower scheduling priority.
        os.setpriority(os.PRIO_PROCESS, 0, 10)
    # Resolve once so preflight, session identity and QEMU use the same devices.
    # Cleanup/info must remain possible even if the GPU inventory is unavailable.
    if action in ("select", "ensure", "stage", "prepare"):
        configuration = resolve_gpu_configuration(configuration)
    kernel = (
        prerequisites(configuration)
        if action in ("select", "ensure", "stage", "prepare")
        else None
    )

    if action in ("select", "ensure"):
        # Machine selection has no project context. Build the runtime only
        # when a cold project VM can first move its scratch off a full tmpfs.
        print("microvm", flush=True)
        return 0

    if action == "warm-local-base":
        if not os.environ.get("ZENTRALE_LOCAL_VM_ROOT"):
            raise RuntimeError("image preparation requires a local short-chat VM cache")
        cache = cache_directory()
        artifact = configuration["release"]["fedora"]
        if not fedora_base_path(cache, artifact, True).is_file():
            runtime, _, kernel = ensure_ready(cache, configuration, prerequisites(configuration), base_required=False)
            with (cache / "local-tools.lock").open("a") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX)
                provision_base(cache, configuration, runtime, kernel, prepare_tools=True)
        return 0

    if action in ("stage", "prepare", "reset", "remove", "stop", "info"):
        execution = json.load(sys.stdin)["execution"]
        if action in ("stage", "prepare"):
            storage_mounts(execution, configuration.get("storage") or [])
        cache = validate_execution(execution)
        if action == "prepare":
            scope = scope_directory(cache, execution)
            with (scope / "lock").open("a") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX)
                control = ensure_session(
                    scope, configuration, kernel, execution
                )
                proof = json.loads((control / "ready.json").read_text())
                proof["editorPort"] = json.loads(
                    (control / "request.json").read_text()
                )["editorPort"]
                print(json.dumps(proof), flush=True)
            return 0

        if action == "stage":
            print(
                stage(cache, execution, configuration, kernel),
                flush=True,
            )
            return 0

        scope = scope_directory(
            cache, execution, allow_rebind=action in ("reset", "remove", "stop")
        )
        with (scope / "lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            runtime_scope = session_scope(scope)
            control = runtime_scope / "session"
            if action == "info":
                proof = (
                    json.loads((control / "ready.json").read_text())
                    if (control / "ready.json").exists()
                    else {}
                )
                print(
                    json.dumps(
                        dict(
                            proof,
                            persistent=True,
                            running=(control / "supervisor.pid").exists()
                            and alive((control / "supervisor.pid").read_text())
                            and not (control / "stopped").exists(),
                            agentId=execution["agentId"],
                            projectId=execution["projectId"],
                        )
                    )
                )
                return 0
            if action == "reset":
                requests = control / "requests"
                if requests.is_dir() and any(
                    (job / "started").exists()
                    and not (job / "status").exists()
                    and alive((job / "client.pid").read_text())
                    for job in requests.iterdir()
                ):
                    raise RuntimeError("stop running jobs before resetting the MicroVM")

            stop_session(scope)
            if action in ("reset", "remove"):
                (scope / "root.qcow2").unlink(missing_ok=True)
                external = offloaded_disk(scope)
                if external.parent.exists() or external.parent.is_symlink():
                    private_directory(external.parent, create=False)
                    external.unlink(missing_ok=True)
                    external.with_suffix(".partial").unlink(missing_ok=True)
            if action == "remove":
                (scope / "identity.json").unlink(missing_ok=True)
                if runtime_scope != scope:
                    (runtime_scope / "identity.json").unlink(missing_ok=True)
            elif action == "reset":
                identity = {key: execution[key] for key in (
                    "agentId", "projectId", "workspace", "temporaryDirectory",
                )}
                if execution["agentId"].startswith("project-"):
                    identity["installationId"] = execution["installationId"]
                atomic_json(scope / "identity.json", identity)
                if runtime_scope != scope:
                    atomic_json(runtime_scope / "identity.json", identity)
            print(json.dumps({"action": action, "projectFilesPreserved": True}))
            return 0

    if action == "run":
        invocation = Path(sys.argv[3])
        cache = next((root for root in runtime_caches() if invocation.is_relative_to(root)), None)
        parts = invocation.relative_to(cache).parts if cache else ()
        if (
            len(parts) != 5
            or parts[0] not in ("projects", "agents")
            or not re.fullmatch(r"[a-f0-9]{64}", parts[1])
            or parts[2:4] != ("session", "requests")
            or not re.fullmatch(r"[a-f0-9]{32}", parts[4])
            or invocation != invocation.resolve()
        ):
            raise RuntimeError("invalid MicroVM invocation path")
        try:
            private_directory(cache, create=False)
            private_directory(invocation, create=False)
        except FileNotFoundError as error:
            raise InvocationInterrupted("generation_replaced") from error
        return run_invocation(invocation)
    raise RuntimeError("unknown managed MicroVM action")


if __name__ == "__main__":
    try:
        sys.exit(main())
    except CPUTimeLimit as error:
        print("ZENTRALE_VM_CPU_LIMIT " + str(error), file=sys.stderr, flush=True)
        sys.exit(CPU_LIMIT)
    except RecoveryRequired as error:
        print(
            "ZENTRALE_VM_RECOVERY_REQUIRED " + json.dumps({"reason": error.reason}),
            flush=True,
        )
        sys.exit(RECOVERY_REQUIRED)
    except StartupFailure as error:
        print(str(error), file=sys.stderr)
        print(
            "ZENTRALE_VM_STARTUP_FAILED " + json.dumps({"reason": error.reason}),
            flush=True,
        )
        sys.exit(STARTUP_FAILED)
    except InvocationInterrupted as error:
        print(str(error), file=sys.stderr)
        print(
            "ZENTRALE_VM_INVOCATION_INTERRUPTED "
            + json.dumps({"reason": error.reason}),
            file=sys.stderr,
            flush=True,
        )
        sys.exit(INVOCATION_INTERRUPTED)
    except UnavailableError as error:
        if len(sys.argv) < 2 or sys.argv[1] != "select":
            print("MicroVM unavailable: " + str(error), file=sys.stderr)
        sys.exit(UNAVAILABLE)
    except OSError as error:
        if len(sys.argv) >= 2 and sys.argv[1] in ("prepare", "stage") and error.errno in (errno.ENOSPC, errno.EDQUOT):
            print(
                "ZENTRALE_VM_STORAGE_FULL " + json.dumps({
                    "path": error.filename or "",
                    "quota": error.errno == errno.EDQUOT,
                }),
                flush=True,
            )
            sys.exit(STORAGE_FULL)
        print("MicroVM setup failed: " + str(error), file=sys.stderr)
        sys.exit(1)
    except Exception as error:
        print("MicroVM setup failed: " + str(error), file=sys.stderr)
        sys.exit(1)
