#!/usr/bin/python3 -I
"""Minimal PID 1 for the managed guest; no host services or udev are started."""

import hashlib
import tarfile
import zipfile
import ctypes
import json
import os
import runpy
import re
import select
import selectors
from pathlib import Path
import subprocess
import sys
import time
import threading
import signal
import shutil
import socket
import tempfile


LIBC = ctypes.CDLL(None, use_errno=True)
READONLY, NOSUID, NODEV, NOEXEC, BIND = 1, 2, 4, 8, 4096
CONTROL = "/run/zentrale-control"


def mount(source, target, filesystem=None, flags=0, options=None):
    values = [
        value.encode() if value is not None else None
        for value in (source, target, filesystem, options)
    ]
    if (
        LIBC.mount(values[0], values[1], values[2], ctypes.c_ulong(flags), values[3])
        != 0
    ):
        raise OSError(ctypes.get_errno(), "mount " + target)


def initialize_filesystems():
    mount("proc", "/proc", "proc", NOSUID | NODEV | NOEXEC)
    mount("sysfs", "/sys", "sysfs", NOSUID | NODEV | NOEXEC)
    mount("devtmpfs", "/dev", "devtmpfs", NOSUID | NOEXEC)
    mount("tmpfs", "/run", "tmpfs", NOSUID | NODEV, "mode=0755")
    mount("tmpfs", "/tmp", "tmpfs", NOSUID | NODEV, "mode=1777")
    for target, filesystem, options in [
        ("/dev/shm", "tmpfs", "mode=1777"),
        ("/dev/pts", "devpts", "newinstance,ptmxmode=0666,mode=0620"),
    ]:
        os.makedirs(target, exist_ok=True)
        mount(filesystem, target, filesystem, NOSUID | NOEXEC, options)

    exports = []
    for part in Path("/proc/cmdline").read_text().split():
        match = re.fullmatch(
            r"virtme_initmount([0-9]+)=(/run/zentrale-(workspace|temporary|control|kernel|nvidia|worker|editor|storage-[0-7]))",
            part,
        )
        if match:
            exports.append((int(match[1]), match[2], match[3] in ("kernel", "nvidia", "worker", "editor")))
    if not {"/run/zentrale-workspace", "/run/zentrale-temporary", CONTROL}.issubset(
        {entry[1] for entry in exports}
    ):
        raise RuntimeError("required VM exports are missing")

    for index, target, readonly in sorted(exports):
        os.makedirs(target, exist_ok=True)
        flags = NOSUID | NODEV | (READONLY if readonly else 0)
        mount(
            "virtme.initmount" + str(index),
            target,
            "9p",
            flags,
            "version=9p2000.L,trans=virtio,access=any,msize=524288,cache=none",
        )


def load_module(name):
    root = (
        "/run/zentrale-kernel"
        if Path("/run/zentrale-kernel/lib/modules").is_dir()
        else "/"
    )
    result = subprocess.run(
        ["/usr/sbin/modprobe", "--config", "/dev/null", "--dirname", root, "--", name],
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        raise RuntimeError(
            "load guest module " + name + ": " + result.stderr.strip()[-2000:]
        )


def enable_free_page_reporting(devices=Path("/sys/bus/virtio/devices")):
    try:
        for device in devices.glob("virtio*"):
            if (device / "device").read_text().strip() != "0x0005":  # Balloon
                continue
            if not (device / "driver").is_symlink():
                load_module("virtio_balloon")
            if not (device / "driver").is_symlink():
                return False
            # sysfs lists feature bits starting at bit zero.
            return (device / "features").read_text()[5:6] == "1"  # VIRTIO_BALLOON_F_REPORTING
    except (OSError, RuntimeError) as error:
        print("MicroVM free-page reporting unavailable: " + str(error), file=sys.stderr)
    return False


def discover_ports():
    load_module("virtio_console")
    expected = {
        "virtme.stdin",
        "virtme.stdout",
        "virtme.stderr",
        "virtme.dev_stdout",
        "virtme.dev_stderr",
        "virtme.ret",
    }
    ports = {}
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        for entry in Path("/sys/class/virtio-ports").glob("*"):
            name = (entry / "name").read_text(encoding="ascii").strip()
            device = Path("/dev") / entry.name
            if name in expected and device.exists():
                ports[name] = str(device)
        if expected == ports.keys():
            break
        time.sleep(0.02)
    else:
        raise RuntimeError(
            "MicroVM I/O ports did not appear: "
            + ", ".join(sorted(expected - ports.keys()))
        )

    directory = Path("/dev/virtio-ports")
    directory.mkdir(exist_ok=True)
    for name, device in ports.items():
        (directory / name).symlink_to(device)
    for name, destination in [
        ("stdin", "/proc/self/fd/0"),
        ("stdout", ports["virtme.dev_stdout"]),
        ("stderr", ports["virtme.dev_stderr"]),
    ]:
        target = Path("/dev") / name
        target.unlink(missing_ok=True)
        target.symlink_to(destination)
    return ports


def enable_memory_hotplug(devices=Path("/sys/bus/virtio/devices")):
    try:
        load_module("virtio_mem")
        return any(
            (device / "device").read_text().strip() == "0x0018" and (device / "driver").is_symlink()
            for device in devices.glob("virtio*")
        )
    except (OSError, RuntimeError) as error:
        print("MicroVM memory hotplug unavailable: " + str(error), file=sys.stderr)
        return False


def configure_network(enabled, gateway=None):
    busybox = CONTROL + "/busybox"
    subprocess.run([busybox, "ip", "link", "set", "lo", "up"], check=True)
    if not enabled:
        return
    load_module("virtio_net")
    deadline = time.monotonic() + 5
    while not Path("/sys/class/net/eth0").exists():
        if time.monotonic() >= deadline:
            raise RuntimeError("MicroVM network device did not appear")
        time.sleep(0.02)

    commands = [
        ["link", "set", "eth0", "up"],
        ["addr", "add", "10.0.2.15/24", "dev", "eth0"],
    ]
    for arguments in commands:
        subprocess.run([busybox, "ip"] + arguments, check=True)

    if gateway:
        networking = runpy.run_path(CONTROL + "/network.py", run_name="zentrale_guest_network")
        networking["connect_tunnel"](gateway, FEDORA, busybox, load_module)
        dns = gateway["dns"]
    else:
        subprocess.run([busybox, "ip", "route", "add", "default", "via", "10.0.2.2"], check=True)
        dns = "10.0.2.3"
    resolver = Path("/run/zentrale-resolv.conf")
    resolver.write_text(f"nameserver {dns}\n", encoding="ascii")
    resolver.chmod(0o644)
    target = Path("/etc/resolv.conf").resolve()
    if not target.exists():
        target.parent.mkdir(parents=True, exist_ok=True)
        target.touch()
    mount(str(resolver), str(target), flags=BIND)


FEDORA = "/run/fedora"
GUEST_ENV = {
    "PATH": "/usr/sbin:/usr/bin:/sbin:/bin",
    "HOME": "/root",
    "LANG": "C.UTF-8",
}
STANDARD_PACKAGES = {
    "fish": ("fish",),
    "git-core": ("git",),
    "libstdc++": ("/usr/lib64/libstdc++.so.6",),
    "libatomic": ("/usr/lib64/libatomic.so.1",),
    "ripgrep": ("rg",),
    "fd-find": ("fd",),
    "cloc": ("cloc",),
    "tree": ("tree",),
    "sudo": ("sudo",),
    "bat": ("bat",),
    "yq": ("yq",),
    "jc": ("jc",),
    "sqlite": ("sqlite3",),
    "miller": ("mlr",),
    "perl-interpreter": ("perl",),
    "git-delta": ("delta",),
    "direnv": ("direnv",),
    "just": ("just",),
    "podman": ("podman",),
    "podman-compose": ("podman-compose",),
    "uv": ("uv",),
    "bubblewrap": ("bwrap",),
    "crun": ("crun",),
    "passt": ("pasta",),
    "python3": ("python3",),
    "python3-pip": ("pip3",),
    "curl": ("curl",),
    "openssh-clients": ("ssh", "scp"),
    "jq": ("jq",),
    "less": ("less",),
    "file": ("file",),
    "findutils": ("find", "xargs"),
    "diffutils": ("diff", "cmp"),
    "patch": ("patch",),
    "tar": ("tar",),
    "gzip": ("gzip",),
    "bzip2": ("bzip2",),
    "xz": ("xz",),
    "unzip": ("unzip",),
    "zip": ("zip",),
    "which": ("which",),
    "procps-ng": ("ps", "pgrep"),
    "util-linux-core": ("flock",),
    "util-linux-script": ("script",),
    "make": ("make",),
}


def project_exports():
    return [
        ("workspace", "/home/zentrale/project"),
        ("temporary", "/tmp/zentrale"),
    ]


def prepare_fedora(request):
    load_module("virtio_blk")
    if request.get("chatImage"):
        load_module("squashfs")
        load_module("overlay")
    else:
        load_module("ext4")
    deadline = time.monotonic() + 10
    while not Path("/dev/vda").exists():
        if time.monotonic() >= deadline:
            raise RuntimeError("Fedora disk did not appear")
        time.sleep(0.05)
    if request.get("provision"):
        subprocess.run(["/usr/sbin/mkfs.ext4", "-q", "-F", "/dev/vda"], check=True)
    os.makedirs(FEDORA, exist_ok=True)
    if request.get("chatImage"):
        for name in ("base", "upper", "work"):
            Path("/run", name).mkdir()
        mount("/dev/vda", "/run/base", "squashfs", READONLY | NOSUID | NODEV)
        mount("overlay", FEDORA, "overlay", NOSUID | NODEV,
              "lowerdir=/run/base,upperdir=/run/upper,workdir=/run/work")
    else:
        mount("/dev/vda", FEDORA, "ext4", NOSUID | NODEV)
    if request.get("provision"):
        # The verified OCI archive is expanded only inside the VM. The host
        # never mounts a guest disk or executes an image's binaries.
        subprocess.run(
            [
                "/usr/bin/tar",
                "--extract",
                "--gzip",
                "--file=" + CONTROL + "/rootfs.tar.gz",
                "--directory=" + FEDORA,
            ],
            check=True,
        )
        if not request.get("prepareTools"):
            # Finish the ext4 transaction before acknowledging a usable base image.
            if LIBC.umount(FEDORA.encode()) != 0:
                raise OSError(ctypes.get_errno(), "unmount Fedora base image")
            (Path(CONTROL) / "provisioned").touch()
            return

    # Mount the persistent Fedora disk into the task filesystem view.
    root = Path(FEDORA)
    for name in ("proc", "sys", "dev", "run", "tmp", "home/zentrale"):
        (root / name).mkdir(parents=True, exist_ok=True)
    mount("tmpfs", str(root / "run"), "tmpfs", NOSUID | NODEV, "mode=0755")
    mount("tmpfs", str(root / "tmp"), "tmpfs", NOSUID | NODEV, "mode=1777")
    mount("tmpfs", str(root / "dev"), "tmpfs", NOSUID | NOEXEC, "mode=0755")
    for name in ("null", "zero", "full", "random", "urandom", "tty"):
        target = root / "dev" / name
        target.touch()
        mount("/dev/" + name, str(target), flags=BIND)
    (root / "dev/shm").mkdir()
    mount("tmpfs", str(root / "dev/shm"), "tmpfs", NOSUID | NODEV | NOEXEC, "mode=1777")
    load_module("tun")
    os.chmod("/dev/net/tun", 0o666)
    (root / "dev/net").mkdir()
    (root / "dev/net/tun").touch()
    mount("/dev/net/tun", str(root / "dev/net/tun"), flags=BIND)
    (root / "dev/pts").mkdir()
    mount(
        "devpts",
        str(root / "dev/pts"),
        "devpts",
        NOSUID | NOEXEC,
        "newinstance,ptmxmode=0666,mode=0620",
    )
    (root / "dev/ptmx").symlink_to("pts/ptmx")
    (root / "dev/fd").symlink_to("/proc/self/fd")
    for number, name in enumerate(("stdin", "stdout", "stderr")):
        (root / "dev" / name).symlink_to("/proc/self/fd/" + str(number))
    mount("sysfs", str(root / "sys"), "sysfs", READONLY | NOSUID | NODEV | NOEXEC)
    # CUDA and other startup probes need /proc even when no package install
    # runs. Individual jobs later mount their own PID namespace's procfs.
    mount("proc", str(root / "proc"), "proc", NOSUID | NODEV | NOEXEC)
    for source, destination in project_exports() + [
        ("storage-" + str(index), entry["guestPath"])
        for index, entry in enumerate(request.get("storage") or [])
    ]:
        target = root / destination.lstrip("/")
        target.mkdir(parents=True, exist_ok=True)
        mount("/run/zentrale-" + source, str(target), flags=BIND)

    home = root / "home/zentrale"
    os.chown(home, request["uid"], request["gid"])
    passwd = root / "etc/passwd"
    if not any(
        line.startswith("zentrale:") for line in passwd.read_text().splitlines()
    ):
        with passwd.open("a") as output:
            output.write(
                "zentrale:x:{uid}:{gid}:Zentrale agent:/home/zentrale:/bin/bash\n".format(
                    **request
                )
            )
        with (root / "etc/group").open("a") as output:
            output.write("zentrale:x:{gid}:\n".format(**request))

    if request.get("editorDirectory"):
        editor = root / "opt/zentrale/editor"
        editor.mkdir(parents=True, exist_ok=True)
        mount("/run/zentrale-editor", str(editor), flags=BIND)
        bridge = root / "opt/zentrale/editor-bridge.py"
        bridge.write_bytes((Path(CONTROL) / "editor-bridge.py").read_bytes())

    resolver = root / "etc/resolv.conf"
    resolver.unlink(missing_ok=True)
    nameserver = (request.get("gateway") or {}).get("dns", "10.0.2.3")
    resolver.write_text(f"nameserver {nameserver}\n", encoding="ascii")
    LIBC.prctl(4, 0, 0, 0, 0)  # PR_SET_DUMPABLE: task roots cannot inspect PID 1.


def enter_guest(root):
    def enter():
        os.chroot(root)
        os.chdir("/")

    return enter


class PackageInstallFailure(RuntimeError):
    def __init__(self, reason, message):
        self.reason = reason
        super().__init__(message)


def package_journal(root):
    journal = root / "var/lib/zentrale/package-install.json"
    if not journal.resolve().is_relative_to(root.resolve()):
        raise RuntimeError("package installation journal leaves the guest filesystem")
    return journal


def pending_packages(root):
    journal = package_journal(root)
    if not journal.exists():
        return []
    if journal.stat().st_size > 8192:
        raise RuntimeError("invalid package installation journal")
    packages = json.loads(journal.read_text())
    if not isinstance(packages, list) or not all(
        isinstance(name, str) and re.fullmatch(r"[a-z0-9][a-z0-9+_.-]*", name)
        for name in packages
    ):
        raise RuntimeError("invalid package installation journal")
    return packages


def run_package_manager(arguments, root, timeout=900, idle_timeout=300):
    # Progress extends the inactivity budget, never the overall startup budget.
    # Kill the whole transaction group before rebooting, including RPM scripts.
    started = last_output = time.monotonic()
    with subprocess.Popen(
        arguments,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        preexec_fn=enter_guest(root),
        env=GUEST_ENV,
        start_new_session=True,
    ) as process:
        try:
            with selectors.DefaultSelector() as output:
                output.register(process.stdout, selectors.EVENT_READ)
                while process.poll() is None or output.get_map():
                    now = time.monotonic()
                    remaining = min(started + timeout, last_output + idle_timeout) - now
                    if remaining <= 0:
                        raise PackageInstallFailure(
                            "package_install_timeout",
                            "Fedora package installation timed out; transaction saved for retry",
                        )
                    for key, _ in output.select(min(remaining, 0.5)):
                        chunk = os.read(key.fd, 65536)
                        if not chunk:
                            output.unregister(key.fileobj)
                            continue
                        last_output = time.monotonic()
                        sys.stdout.write(chunk.decode("utf-8", errors="replace"))
                        sys.stdout.flush()
            if process.wait() != 0:
                raise PackageInstallFailure(
                    "package_install_failed",
                    "Fedora package installation failed; transaction saved for retry",
                )
        except BaseException:
            try:
                os.killpg(process.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                pass
            finally:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.wait()
            raise


def install_guest_packages(root, packages):
    manager = next(
        (
            name
            for name in ("microdnf", "dnf5", "dnf")
            if (root / "usr/bin" / name).is_file()
        ),
        None,
    )
    if manager is None:
        raise RuntimeError(
            "Fedora package manager is missing; cannot install " + ", ".join(packages)
        )

    if not (root / "proc/self/stat").is_file():
        mount("proc", str(root / "proc"), "proc", NOSUID | NODEV | NOEXEC)
    journal = package_journal(root)
    journal.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(
        mode="w", dir=journal.parent, delete=False
    ) as saved:
        json.dump(packages, saved)
        saved.flush()
        os.fsync(saved.fileno())
    os.replace(saved.name, journal)
    descriptor = os.open(journal.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(descriptor)
    finally:
        os.close(descriptor)
    run_package_manager(
        [
            "/usr/bin/" + manager,
            "-y",
            "--setopt=install_weak_deps=0",
            "install",
            *packages,
        ],
        root,
    )
    journal.unlink()


def missing_standard_packages(root):
    # Resolve commands inside the chroot too: a guest's absolute symlink must
    # never be mistaken for a working executable in the host tooling root.
    arguments = [
        item
        for package, commands in STANDARD_PACKAGES.items()
        for command in commands
        for item in (package, command)
    ]
    result = subprocess.run(
        [
            "/bin/sh",
            "-c",
            """while [ "$#" -gt 0 ]; do
    package=$1; command=$2; shift 2
    case "$command" in
        /*) test -f "$command" ;;
        *) command -v "$command" >/dev/null 2>&1 ;;
    esac || printf '%s\\n' "$package"
done""",
            "standard-packages",
            *arguments,
        ],
        check=True,
        capture_output=True,
        text=True,
        timeout=15,
        preexec_fn=enter_guest(root),
        env=GUEST_ENV,
    )
    missing = set(result.stdout.splitlines())
    if missing.difference(STANDARD_PACKAGES):
        raise RuntimeError("invalid standard package probe result")
    return [package for package in STANDARD_PACKAGES if package in missing]


def prepare_standard_packages(root):
    # Commands can already exist when an interrupted RPM transaction has not
    # finished. Replay its package set even if the executable probe succeeds.
    pending = pending_packages(root)
    # Older transactions may include tools now installed from upstream releases.
    rpm_packages = [name for name in pending if name not in ("python3-csvkit", "sd")]
    missing = list(
        dict.fromkeys([*rpm_packages, *missing_standard_packages(root)])
    )
    if not missing:
        if pending:
            package_journal(root).unlink()
        return
    # Keep working providers such as curl-minimal, rather than replacing them
    # just because their RPM name differs from the default package name.
    install_guest_packages(root, list(dict.fromkeys(["ca-certificates", *missing])))

    remaining = missing_standard_packages(root)
    if remaining:
        raise RuntimeError(
            "Fedora standard tools are still missing: " + ", ".join(remaining)
        )


def prepare_standard_binaries(root, tools):
    """Install verified upstream CLIs entirely inside the guest, once per disk."""
    destination = root / "usr/local/bin"
    destination.mkdir(parents=True, exist_ok=True)
    cache = root / "var/cache/zentrale/tools"
    cache.mkdir(parents=True, exist_ok=True)
    for name, artifact in tools.items():
        digest = artifact["sha256"]
        if not re.fullmatch(r"[a-f0-9]{64}", digest):
            raise RuntimeError("invalid standard tool checksum")
        receipt = cache / (name + ".json")
        members = artifact["members"]
        if receipt.exists() and receipt.read_text() == digest and all(
            (destination / command).is_file() for command in members
        ):
            continue
        archive = cache / (digest + ".download")
        if not archive.exists() or hashlib.sha256(archive.read_bytes()).hexdigest() != digest:
            archive.unlink(missing_ok=True)
            subprocess.run(
                ["curl", "--fail", "--location", "--proto", "=https", "--retry", "3",
                 "--max-time", "180", "--output", "/var/cache/zentrale/tools/" + archive.name,
                 artifact["url"]],
                check=True, timeout=200, preexec_fn=enter_guest(root), env=GUEST_ENV,
            )
        if archive.stat().st_size > 256 * 1024 * 1024:
            raise RuntimeError("standard tool archive exceeds size limit")
        if hashlib.sha256(archive.read_bytes()).hexdigest() != digest:
            archive.unlink()
            raise RuntimeError("standard tool checksum mismatch: " + name)
        for command, member in members.items():
            if not re.fullmatch(r"[a-zA-Z0-9_-]+", command):
                raise RuntimeError("invalid standard tool command name")
            if artifact["format"] == "raw":
                content = archive.read_bytes()
            elif artifact["format"] == "zip":
                with zipfile.ZipFile(archive) as package:
                    entries = [item for item in package.infolist() if Path(item.filename).name == member and not item.is_dir()]
                    if len(entries) != 1 or entries[0].file_size > 256 * 1024 * 1024:
                        raise RuntimeError("invalid standard tool archive member: " + member)
                    content = package.read(entries[0])
            elif artifact["format"] == "tar":
                with tarfile.open(archive) as package:
                    entries = [item for item in package.getmembers() if Path(item.name).name == member and item.isfile()]
                    if len(entries) != 1 or entries[0].size > 256 * 1024 * 1024:
                        raise RuntimeError("invalid standard tool archive member: " + member)
                    content = package.extractfile(entries[0]).read()
            else:
                raise RuntimeError("unsupported standard tool archive format")
            temporary = destination / ("." + command + ".new")
            temporary.unlink(missing_ok=True)
            with temporary.open("xb") as target:
                target.write(content)
                target.flush()
                os.fsync(target.fileno())
            temporary.chmod(0o755)
            os.replace(temporary, destination / command)
        receipt.write_text(digest)
        archive.unlink()
    python = destination / "python"
    if not python.exists():
        python.symlink_to("/usr/bin/python3")


def prepare_csvkit(root, requirements):
    """Keep the hash-locked Python tools in their own guest environment."""
    if not requirements:
        return
    lock = "\n".join(requirements) + "\n"
    version = hashlib.sha256(lock.encode()).hexdigest()[:16]
    guest_path = "/opt/zentrale/csvkit-" + version
    directory = root / guest_path.lstrip("/")
    receipt = directory / "installed.txt"
    commands = (
        "csvclean", "csvcut", "csvformat", "csvgrep", "csvjoin", "csvjson",
        "csvlook", "csvpy", "csvsort", "csvsql", "csvstack", "csvstat",
        "in2csv", "sql2csv",
    )
    scripts = [directory / "bin" / name for name in commands]
    if not receipt.is_file() or not all(script.is_file() for script in scripts):
        if directory.exists():
            shutil.rmtree(directory)
        directory.mkdir(parents=True)
        (directory / "requirements.txt").write_text(lock, encoding="utf-8")
        python = ["/usr/bin/python3", "-I", "-m"]
        for command in (
            ["venv", "--without-pip", guest_path],
            [
                "pip", "--python", guest_path, "--disable-pip-version-check", "install",
                "--no-cache-dir", "--require-hashes", "--only-binary=:all:",
                "--index-url", "https://pypi.org/simple", "-r", guest_path + "/requirements.txt",
            ],
        ):
            subprocess.run(
                python + command, check=True, timeout=180,
                preexec_fn=enter_guest(root), env=GUEST_ENV,
            )
        if not all(script.is_file() for script in scripts):
            raise RuntimeError("csvkit installation is missing command scripts")
        receipt.touch()
    destination = root / "usr/local/bin"
    for name in commands:
        link, target = destination / name, guest_path + "/bin/" + name
        if link.is_symlink() and os.readlink(link) == target:
            continue
        temporary = destination / ("." + name + ".new")
        temporary.unlink(missing_ok=True)
        temporary.symlink_to(target)
        os.replace(temporary, link)


def prepare_podman_launcher(root):
    directory = root / "opt/zentrale/bin"
    if directory.resolve() != directory:
        raise RuntimeError("Podman launcher directory must not contain symlinks")
    directory.mkdir(parents=True, exist_ok=True)
    launcher = directory / "podman"
    launcher.unlink(missing_ok=True)
    # Buildah puts the build-context overlay under TMPDIR, even with VFS
    # image storage. Use the guest's ext4 disk for the shared scratch default.
    with launcher.open("x", encoding="ascii") as output:
        output.write("""#!/bin/sh
case "${TMPDIR:-}" in
    /tmp/zentrale|/tmp/zentrale/) export TMPDIR=/var/tmp ;;
esac
exec /usr/bin/podman "$@"
""")
    launcher.chmod(0o755)


def prepare_guest_administration(root, request):
    # Agent tasks retain no_new_privs and a nosuid root mount. Only the trusted
    # browser-terminal launcher enables sudo in its private mount namespace.
    sudoers = root / "etc/sudoers.d/zentrale-terminal"
    sudoers.parent.mkdir(parents=True, exist_ok=True)
    sudoers.write_text("zentrale ALL=(root) NOPASSWD: ALL\n")
    sudoers.chmod(0o440)
    shadow = root / "etc/shadow"
    accounts = shadow.read_text().splitlines() if shadow.exists() else []
    if not any(line.startswith("zentrale:") for line in accounts):
        accounts.append("zentrale:!:%d:0:99999:7:::" % (time.time() // 86400))
        shadow.write_text("\n".join(accounts) + "\n")
        shadow.chmod(0o600)
    runtime = root / ("run/user/" + str(request["uid"]))
    runtime.mkdir(parents=True, exist_ok=True)
    runtime.chmod(0o700)
    os.chown(runtime, request["uid"], request["gid"])
    containers = root / "etc/containers"
    containers.mkdir(parents=True, exist_ok=True)
    # Single-UID rootless Podman needs no setuid newuidmap or guest sudo. Keep
    # its storage on the persistent guest disk rather than a host 9p export.
    (containers / "storage.conf").write_text(
        '[storage]\ndriver="vfs"\n'
        '[storage.options.vfs]\nignore_chown_errors="true"\n'
    )
    prepare_container_cgroups(request["uid"], request["gid"])
    # Load Netavark's modules before it enters a user namespace. Overlay also
    # lets guests reopen existing Podman stores that selected that driver.
    for module in (
        "bridge", "veth", "nf_tables", "nft_chain_nat", "nft_masq", "nft_ct",
        "nft_fib_inet", "overlay",
    ):
        load_module(module)
    (containers / "containers.conf").write_text(
        '[engine]\ncgroup_manager="cgroupfs"\nevents_logger="file"\n'
        '[network]\nfirewall_driver="nftables"\n'
    )
    prepare_podman_launcher(root)


def prepare_container_cgroups(uid, gid):
    # The cgroup2 hierarchy is wholly inside the guest. Only the workload
    # subtree is delegated. PID 1 and the relay stay in the root cgroup.
    root = Path("/sys/fs/cgroup")
    mount("cgroup2", str(root), "cgroup2", NOSUID | NODEV | NOEXEC)
    controllers = (root / "cgroup.controllers").read_text().split()
    enable = " ".join("+" + name for name in controllers)
    if enable:
        (root / "cgroup.subtree_control").write_text(enable)
    delegated = root / "zentrale"
    delegated.mkdir()
    if enable:
        (delegated / "cgroup.subtree_control").write_text(enable)
    commands = delegated / "commands"
    commands.mkdir()
    for directory in (delegated, commands):
        for name in ("cgroup.procs", "cgroup.threads", "cgroup.subtree_control"):
            os.chown(directory / name, uid, gid)
        os.chown(directory, uid, gid)


def prepare_user_shell(root):
    """Install the interactive shell in the guest, preserving its persistent disk."""
    fish = root / "usr/bin/fish"
    if not fish.is_file():
        install_guest_packages(root, ["fish"])
        if not fish.is_file():
            raise RuntimeError("Fedora fish installation did not provide /usr/bin/fish")

    passwd = root / "etc/passwd"
    accounts = passwd.read_text().splitlines()
    for index, account in enumerate(accounts):
        fields = account.split(":")
        # Migrate the previous default; retain a deliberately selected other shell.
        if (
            len(fields) == 7
            and fields[0] == "zentrale"
            and fields[6] in ("/bin/bash", "/bin/sh", "/usr/bin/bash", "/usr/bin/sh")
        ):
            fields[6] = "/usr/bin/fish"
            accounts[index] = ":".join(fields)
    passwd.write_text("\n".join(accounts) + "\n")

    shells = root / "etc/shells"
    allowed = shells.read_text().splitlines() if shells.exists() else []
    if "/usr/bin/fish" not in allowed:
        shells.write_text("\n".join([*allowed, "/usr/bin/fish"]) + "\n")


def prepare_tooling(request):
    """Expose host Python inside a narrow guest filesystem, never host home/cache.

    This keeps fixed file operations available before Python is installed in
    Fedora. Even a project symlink race cannot expose SSH credentials or VM
    control files through the interpreter's filesystem view.
    """
    root = Path("/run/zentrale-tools")
    root.mkdir()
    mount("tmpfs", str(root), "tmpfs", NOSUID | NODEV, "mode=0755")
    for name in ("usr", "bin", "sbin", "lib", "lib64"):
        source = Path("/") / name
        if source.is_dir():
            target = root / name
            target.mkdir()
            mount(str(source), str(target), flags=BIND)
    for name in ("proc", "sys", "dev", "run", "tmp"):
        (root / name).mkdir()
    mount(FEDORA + "/sys", str(root / "sys"), flags=BIND)
    for name in ("null", "zero", "random", "urandom"):
        target = root / "dev" / name
        target.touch()
        mount("/dev/" + name, str(target), flags=BIND)
    (root / "dev/fd").symlink_to("/proc/self/fd")
    for number, name in enumerate(("stdin", "stdout", "stderr")):
        (root / "dev" / name).symlink_to("/proc/self/fd/" + str(number))
    for source, destination in project_exports() + [
        ("storage-" + str(index), entry["guestPath"])
        for index, entry in enumerate(request.get("storage") or [])
    ]:
        target = root / destination.lstrip("/")
        target.mkdir(parents=True, exist_ok=True)
        mount("/run/zentrale-" + source, str(target), flags=BIND)


def save_status(job, code):
    temporary = job / "status.new"
    temporary.write_text(str(code))
    os.replace(temporary, job / "status")


def run_terminal_job(job, streams):
    endpoint = json.loads((job / "terminal.json").read_text())
    with socket.create_connection((streams["TERMINAL_HOST"], endpoint["port"]), timeout=10) as connection:
        connection.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        streams["authenticate_terminal"](connection, bytes.fromhex(endpoint["key"]), host=False)
        connection.settimeout(None)
        process = subprocess.Popen(
            ["/usr/bin/python3", "-I", CONTROL + "/guest.py", str(job)],
            stdin=connection,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            start_new_session=True,
        )
        try:
            poller = select.poll()
            peer = connection.fileno()
            poller.register(peer, select.POLLRDHUP)
            channels = {process.stdout.fileno(): 1, process.stderr.fileno(): 2}
            for descriptor in channels:
                poller.register(descriptor, select.POLLIN)
            while channels:
                for descriptor, _ in poller.poll():
                    if descriptor == peer:
                        # The daemon's host-side relay owns this terminal.
                        # Closing its socket releases the shell even when 9p hangs.
                        return
                    data = os.read(descriptor, streams["TERMINAL_CHUNK_BYTES"])
                    if data:
                        streams["send_terminal_frame"](connection, channels[descriptor], data)
                    else:
                        poller.unregister(descriptor)
                        del channels[descriptor]
            code = process.wait()
            streams["send_terminal_frame"](connection, 0, bytes([code if code >= 0 else 128 - code]))
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
            process.stdout.close()
            process.stderr.close()


def run_job(job):
    process = None
    try:
        request = json.loads((job / "request.json").read_text())
        streams = runpy.run_path(str(Path(CONTROL, "streams.py")))
        if request.get("terminalStream"):
            run_terminal_job(job, streams)
            return
        MailboxStream = streams["MailboxStream"]
        cancelled = lambda: (job / "cancel").exists() or Path(CONTROL, "stop").exists()
        process = subprocess.Popen(
            ["/usr/bin/python3", "-I", CONTROL + "/guest.py", str(job)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            start_new_session=True,
        )

        def input_stream():
            try:
                if request.get("protocolIO"):
                    stream = MailboxStream(job, "stdin", cancelled)
                    while process.poll() is None:
                        data = stream.read()
                        if data is None:
                            if cancelled():
                                break
                            time.sleep(0.005)
                        elif not data:
                            break
                        else:
                            process.stdin.write(data)
                            process.stdin.flush()
                    return
                with (job / "stdin").open("rb") as source:
                    while process.poll() is None:
                        data = source.read(65536)
                        if data:
                            process.stdin.write(data)
                            process.stdin.flush()
                        elif (job / "stdin.eof").exists():
                            break
                        else:
                            time.sleep(0.03)
            except (BrokenPipeError, OSError):
                pass
            finally:
                process.stdin.close()

        def output_stream(source, name):
            output = MailboxStream(job, name, cancelled)
            try:
                while data := source.read1(65536):
                    output.write(data)
            except OSError:
                pass  # Cancellation must release a writer under backpressure.
            finally:
                output.close()
                source.close()

        threads = [threading.Thread(target=input_stream, daemon=True)]
        for name in ("stdout", "stderr"):
            threads.append(
                threading.Thread(
                    target=output_stream,
                    args=(getattr(process, name), name),
                    daemon=True,
                )
            )
        for thread in threads:
            thread.start()

        while process.poll() is None:
            if (job / "cancel").exists() or Path(CONTROL, "stop").exists():
                # The launcher forwards this to the PID-namespace init. Killing
                # that init also removes descendants that changed process groups.
                process.send_signal(signal.SIGTERM)
                try:
                    process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    process.kill()
                break
            time.sleep(0.05)

        code = process.wait()
        for thread in threads[1:]:
            thread.join()
        save_status(job, code if code >= 0 else 128 - code)
    except BaseException as error:
        (job / "stderr").write_text("MicroVM task failed: " + str(error))
        save_status(job, 125)
    finally:
        if process is not None and process.poll() is None:
            process.kill()
            process.wait()


def dispatch_jobs(requests, workers):
    for job in requests.iterdir():
        worker = workers.get(job.name)
        if (job / "acknowledged").exists():
            if worker is None or not worker.is_alive():
                # Once the worker has drained its streams, the host owns
                # cleanup. Keep recursive deletion off the 9p dispatcher.
                try:
                    (job / "reclaimable").touch()
                except FileNotFoundError:
                    pass  # The host already retired the mailbox.
                workers.pop(job.name, None)
            continue
        if worker is None and (job / "started").exists() and not (job / "status").exists():
            worker = threading.Thread(target=run_job, args=(job,), daemon=True)
            workers[job.name] = worker
            worker.start()


def report_startup_phase(phase):
    temporary = Path(CONTROL, "startup-phase.new")
    temporary.write_text(phase, encoding="ascii")
    os.replace(temporary, Path(CONTROL, "startup-phase"))


def serve_jobs(request):
    report_startup_phase("vm_allocating_memory" if request.get("memorySocket") else "vm_preparing_guest")
    free_page_reporting = enable_free_page_reporting()
    if request.get("memorySocket"):
        control = Path(CONTROL)
        if not free_page_reporting:
            (control / "balloon-unavailable").touch()
            raise RuntimeError("guest kernel did not negotiate VirtIO memory reporting")
        if request.get("memoryMode") == "hotplug" and not enable_memory_hotplug():
            (control / "hotplug-unavailable").touch()
            raise RuntimeError("guest kernel did not initialize VirtIO memory hotplug")
        # The host enforces the startup and allocation timeouts. Large
        # balloons on slow hosts can take longer while still making progress.
        while not (control / "memory-ready").exists():
            if (control / "stop").exists():
                return
            time.sleep(0.1)
        report_startup_phase("vm_preparing_guest")
    prepare_fedora(request)
    if request.get("provision") and not request.get("prepareTools"):
        return
    nvidia = None
    if request.get("gpuBackend") == "nvidia":
        nvidia = runpy.run_path(CONTROL + "/nvidia.py", run_name="zentrale_nvidia")
        nvidia["initialize_guest"](Path(FEDORA), request, load_module, mount, BIND)
    socket.sethostname("zentrale-microvm")
    configure_network(
        not request.get("chatImage") or request.get("network", False),
        request.get("gateway"),
    )
    if request.get("buildImage"):
        destination = Path(FEDORA, "opt/worker")
        destination.mkdir(parents=True, exist_ok=True)
        mount("/run/zentrale-worker", str(destination), flags=BIND)
        run_package_manager(["/bin/sh", "-ec", request["buildImage"]], Path(FEDORA))
        os.sync()
        (Path(CONTROL) / "provisioned").touch()
        return
    if request.get("chatImage"):
        prepare_container_cgroups(request["uid"], request["gid"])
    else:
        report_startup_phase("vm_installing_packages")
        prepare_standard_packages(Path(FEDORA))
        report_startup_phase("vm_preparing_tools")
        prepare_user_shell(Path(FEDORA))
        prepare_standard_binaries(Path(FEDORA), request.get("standardTools", {}))
        prepare_csvkit(Path(FEDORA), request.get("csvkitRequirements", []))
        if request.get("prepareTools"):
            os.sync()
            (Path(CONTROL) / "provisioned").touch()
            return
        prepare_guest_administration(Path(FEDORA), request)
        prepare_tooling(request)
    proof = {
        "os": "fedora",
        "version": "45",
        "bootId": Path("/proc/sys/kernel/random/boot_id").read_text().strip(),
        "vcpus": os.cpu_count(),
        "workspaceHealth": True,
        "terminalStream": True,
        "freePageReporting": free_page_reporting,
        "memoryMaxMiB": request.get("memoryMiB", 4096),
        "managedMemory": bool(request.get("memorySocket")),
        "gpuDevices": request.get("gpuDevices", []),
        "storage": [
            {"id": entry["id"], "path": entry["guestPath"]}
            for entry in request.get("storage") or []
        ],
    }
    if proof["gpuDevices"]:
        proof["guestGPUs"] = guest_gpus()
        if not proof["guestGPUs"]:
            raise RuntimeError(
                "the MicroVM guest did not enumerate a passed-through GPU"
            )
    if nvidia:
        proof["gpuBackend"] = "nvidia"
        proof["gpuInventory"] = nvidia["verify_guest"](Path(FEDORA))
    control = Path(CONTROL)
    requests = control / "requests"
    heartbeat = control / "heartbeat"
    heartbeat.touch()
    temporary = Path(CONTROL, "ready.new")
    temporary.write_text(json.dumps(proof))
    os.replace(temporary, Path(CONTROL, "ready.json"))

    workers = {}
    workspace_probe = None
    last_heartbeat = time.monotonic()
    while not (control / "stop").exists():
        workspace_probe = respond_to_health_check(control, workspace_probe)
        if time.monotonic() - last_heartbeat >= 1:
            heartbeat.touch()
            last_heartbeat = time.monotonic()
        dispatch_jobs(requests, workers)
        time.sleep(0.05)
    for worker in workers.values():
        worker.join(timeout=5)


def write_health_response(response, nonce, workspace=False):
    temporary = response.with_name(".health-response-" + nonce)
    proof = {"nonce": nonce}
    if workspace:
        proof["workspace"] = True
    temporary.write_text(json.dumps(proof))
    os.replace(temporary, response)


def confirm_workspace_health(response, nonce):
    healthy = True
    try:
        # A fresh name forces a lookup through the workspace export.
        Path("/run/zentrale-workspace", ".zentrale-health-" + nonce).stat()
    except FileNotFoundError:
        pass
    except OSError:
        healthy = False
    try:
        write_health_response(response, nonce, workspace=healthy)
    except FileNotFoundError:
        pass  # The session is already being removed.


def respond_to_health_check(control, workspace_probe=None):
    request, response = control / "health.request", control / "health.response"
    try:
        query = json.loads(request.read_text())
        nonce = query.get("nonce", "")
        if not re.fullmatch(r"[a-f0-9]{32}", nonce):
            return workspace_probe
        if response.exists() and json.loads(response.read_text()).get("nonce") == nonce:
            return workspace_probe
        if query.get("checkWorkspace") is True:
            # A blocked 9p lookup must not stop the heartbeat or other jobs.
            if workspace_probe is None or not workspace_probe.is_alive():
                workspace_probe = threading.Thread(
                    target=confirm_workspace_health, args=(response, nonce), daemon=True
                )
                workspace_probe.start()
        else:
            write_health_response(response, nonce)
    except (FileNotFoundError, ValueError):
        pass  # The host may replace a request while it is being inspected.
    return workspace_probe


def guest_gpus():
    devices = []
    for device in Path("/sys/bus/pci/devices").iterdir():
        if int((device / "class").read_text().strip(), 16) >> 16 == 0x03:
            driver = device / "driver"
            devices.append(
                {
                    "address": device.name,
                    "vendor": (device / "vendor").read_text().strip(),
                    "device": (device / "device").read_text().strip(),
                    "driver": driver.resolve().name if driver.exists() else "none",
                }
            )
    return devices


def main():
    ports = {}
    status = 125
    try:
        initialize_filesystems()
        ports = discover_ports()
        for number, name in [(1, "virtme.stdout"), (2, "virtme.stderr")]:
            descriptor = os.open(ports[name], os.O_WRONLY)
            os.dup2(descriptor, number)
            os.close(descriptor)
        request = json.loads(Path(CONTROL, "request.json").read_text())
        serve_jobs(request)
        status = 0
    except BaseException as error:
        if isinstance(error, PackageInstallFailure):
            Path(CONTROL, "startup-failure.json").write_text(
                json.dumps({"reason": error.reason})
            )
        print(
            "MicroVM guest initialization failed: " + str(error),
            file=sys.stderr,
            flush=True,
        )
    finally:
        sys.stdout.flush()
        sys.stderr.flush()
        os.sync()
        if "virtme.ret" in ports:
            with open(ports["virtme.ret"], "w") as result:
                result.write(str(status) + "\n")
        LIBC.reboot(0x4321FEDC)


if __name__ == "__main__":
    main()
