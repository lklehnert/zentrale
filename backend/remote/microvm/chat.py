"""SSH entry point for one leased Fedora MicroVM."""

import errno
import hashlib
import json
import os
import platform
from pathlib import Path
import re
import signal
import shutil
import socket
import subprocess
import sys
import tempfile
import time

import network
import runner


HERE = Path(__file__).resolve().parent


def configuration(selection, *, architecture=None):
    devices = [] if selection in ("cpu", "gpu") else selection.split(",")
    if len(devices) > 16 or len(set(devices)) != len(devices) or any(
        not re.fullmatch(r"[a-f0-9]{4}:[a-f0-9]{2}:[01][a-f0-9]\.[0-7]", device)
        for device in devices
    ):
        raise ValueError("invalid GPU selection")
    sources = {
        name: (HERE / (name + ".py")).read_text()
        for name in ("init", "guest", "network", "streams", "terminal", "vfio", "nvidia", "packages")
    }
    # Only the Docker builder supplies an architecture. This entry point
    # runs on the actual VM host for both local leases and SSH pool members.
    architecture = architecture or platform.machine()
    release = json.loads((HERE / "release.json").read_text())
    arm = release.pop("aarch64", {})
    if architecture == "aarch64":
        release.update(arm)
    elif architecture != "x86_64":
        raise runner.UnavailableError("unsupported Linux MicroVM host architecture")
    recipe = hashlib.sha256((HERE / "image.sh").read_bytes())
    recipe.update(sources["packages"].encode())
    return dict(
        sources, release=release, chatArchitecture=architecture,
        runnerHash="chat-v1", workerDirectory=str(HERE.parent), imageRecipe=recipe.hexdigest(),
        pool=True, gpu=selection != "cpu", gpuDevices=devices,
    )


def workspace(root, chat, *, create=False):
    base = runner.private_directory(root / "workspaces", create=create)
    return runner.private_directory(base / chat, create=create)


def storage_root():
    return Path(os.environ.get("ZENTRALE_LOCAL_VM_ROOT", f"/var/tmp/zentrale-worker-{os.getuid()}"))


def workspace_size(root, chat, timeout=30):
    try:
        path = workspace(root, chat)
    except FileNotFoundError:
        return {"bytes": 0, "exists": False}
    size = subprocess.check_output(
        ["/usr/bin/du", "-sx", "--block-size=1", "--", path], timeout=timeout
    ).split(None, 1)[0]
    return {"bytes": int(size), "exists": True}


def sizes(scopes):
    chats = scopes.split(",")
    if not 1 <= len(chats) <= 64 or any(not re.fullmatch(r"[0-9a-f]{64}", chat) for chat in chats):
        raise ValueError("invalid workspace scopes")
    root = storage_root()
    if root.exists():
        runner.private_directory(root, create=False)
    result = {}
    deadline = time.monotonic() + 30
    for chat in chats:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        try:
            result[chat] = workspace_size(root, chat, remaining)["bytes"]
        except (OSError, RuntimeError, subprocess.SubprocessError):
            result[chat] = None
    print(json.dumps(result))
    return 0


def storage(action, root, chat):
    if action == "usage":
        print(json.dumps(workspace_size(root, chat)))
        return 0
    try:
        path = workspace(root, chat)
    except FileNotFoundError:
        print(json.dumps({"bytes": 0, "exists": False}))
        return 0
    shutil.rmtree(path)
    print(json.dumps({"bytes": 0, "exists": False}))
    return 0


def import_workspace(conversation, directory):
    if not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_.-]{0,79}", conversation):
        raise ValueError("invalid conversation ID")
    root = runner.private_directory(storage_root(), create=False)
    source = Path(directory).resolve(strict=True)
    if not source.is_dir() or runner.within(root, source) or runner.within(source, root):
        raise ValueError("source must be a directory outside the worker cache")

    scope = hashlib.sha256(conversation.encode()).hexdigest()
    with socket.socket(socket.AF_UNIX) as lease:
        lease.bind(f"\0zentrale-{os.getuid()}-{scope}")
        target = workspace(root, scope)
        if any(target.iterdir()):
            raise ValueError("destination workspace is not empty")
        # Stage on the same filesystem and publish only after the copy completes.
        with tempfile.TemporaryDirectory(dir=target.parent, prefix=".import-") as staging:
            copy = Path(staging) / "workspace"
            copy.mkdir(mode=0o700)
            subprocess.run(
                ["/usr/bin/cp", "-a", "--reflink=auto", "--no-preserve=ownership",
                 "--", str(source) + "/.", copy],
                check=True,
            )
            copy.chmod(0o700)
            copy.rename(target)


def memory_storage(path):
    return subprocess.check_output(
        ["/usr/bin/stat", "-f", "-c", "%T", path], timeout=4
    ).strip() == b"tmpfs"


def swap_disabled():
    return (
        len(Path("/proc/swaps").read_text().splitlines()) == 1
        or Path("/sys/fs/cgroup/memory.swap.max").read_text().strip() == "0"
    )


def private_lease(chat):
    if not re.fullmatch("[0-9a-f]{64}", chat) or not swap_disabled() or not memory_storage("/dev/shm"):
        raise ValueError("private VM requires anonymous memory storage without swap")
    root = Path("/dev/shm") / f"zentrale-private-{chat}"
    root.mkdir(mode=0o700)
    owner = root / "owner"
    try:
        owner.write_text(json.dumps(runner.process_reference()))
        print("ZENTRALE_PRIVATE_READY", flush=True)
        os.read(0, 1)
    finally:
        owner.unlink(missing_ok=True)
        # Tell the supervisor to stop before removing its writable export.
        with socket.socket(socket.AF_UNIX) as vm:
            while True:
                try:
                    vm.bind(f"\0zentrale-{os.getuid()}-{chat}")
                    break
                except OSError as error:
                    if error.errno != errno.EADDRINUSE:
                        raise
                    time.sleep(0.1)
            shutil.rmtree(root)


def serve(action, chat, selection, gateway=None, proxy=None, ram=None, lease_owner=None):
    if action not in ("setup", "preflight", "check", "serve", "terminal", "usage", "clear") or not re.fullmatch("[0-9a-f]{64}", chat):
        raise ValueError("invalid worker request")
    os.umask(0o077)
    if ram:
        ram = Path(ram)
        if (ram.parent not in (Path("/zentrale-private"), Path("/dev/shm"))
                or ram.name != f"zentrale-private-{chat}" or not gateway
                or not swap_disabled() or not memory_storage(ram)):
            raise ValueError("private VM requires anonymous memory storage and a protected route")
        ram = runner.private_directory(ram, create=False)
    root = storage_root()
    if action in ("usage", "clear"):
        if not root.exists():
            print(json.dumps({"bytes": 0, "exists": False}))
            return 0
        runner.private_directory(root, create=False)
        if action == "usage":
            return storage(action, root, chat)
        with socket.socket(socket.AF_UNIX) as lease:
            lease.bind(f"\0zentrale-{os.getuid()}-{chat}")
            return storage(action, root, chat)
    os.nice(max(0, 10 - os.nice(0)))
    config = runner.resolve_gpu_configuration(configuration(selection))
    kernel = runner.prerequisites(config)
    if action == "preflight":
        # A pool can contain hundreds of machines. Check prerequisites and
        # the worker without allocating a VM and installing Fedora on each.
        binary = HERE.parent / "images" / config["chatArchitecture"] / "zentrale"
        os.execl(binary, str(binary), "-vm-worker-version")
    command = "exec /opt/zentrale/worker/zentrale -vm-worker-v2"
    interactive = action == "terminal"
    config["chatNetwork"] = action in ("serve", "terminal")
    if interactive:
        command = "exec /bin/bash --noprofile --norc -i"
    elif action == "check":
        command = (
            "set -e\n"
            "for tool in curl rg fd file find git python python3 uv uvx jq sqlite3 qpdf; do \"$tool\" --version >/dev/null; done\n"
            "for tool in pdfinfo pdftotext pdftoppm pdfimages xmllint tree which ps zip unzip xz bzip2 zstd; do command -v \"$tool\" >/dev/null; done\n"
            "test \"$(printf '{\"n\":42}' | jq -r .n)\" = 42\n"
            "test \"$(sqlite3 :memory: 'select 21*2')\" = 42\n"
            "test \"$(file -b --mime-type /usr/bin/bash)\" != application/octet-stream\n"
            "pdftotext -v >/dev/null 2>&1\n"
            "python3 -c 'import os, sys; assert sys.prefix == sys.base_prefix and \"VIRTUAL_ENV\" not in os.environ'\n"
        )
        command += "exec /opt/zentrale/worker/zentrale -vm-worker-version"
        if config.get("gpuBackend") == "nvidia":
            test = (HERE / "check_cuda.py").read_text()
            command = f"set -e\npython3 -I - <<'CUDA'\n{test}\nCUDA\n{command}"
    # Provision shared image assets before exposing any chat directory.
    cache = runner.private_directory(runner.private_directory(root) / "runtime")
    if action == "setup":
        _, image, _ = runner.ensure_ready(cache, config, kernel)
        print(image)
        return 0
    with socket.socket(socket.AF_UNIX) as lease:
        lease.bind(f"\0zentrale-{os.getuid()}-{chat}")
        config["chatLeaseFD"] = lease.fileno()
        if lease_owner:
            if not (ram / "owner").is_file() or not runner.alive(lease_owner):
                raise ValueError("private guest lease expired")
            config["privateLeaseOwner"] = lease_owner
            config["privateLeaseFile"] = str(ram / "owner")
        os.environ["ZENTRALE_PRIVATE_OWNER"] = json.dumps(runner.process_reference())
        os.environ["ZENTRALE_PRIVATE_BASE_CACHE"] = str(cache)
        # The worker bootstrap and its signing capability only traverse
        # mailboxes backed by memory. Leave the regular workspace on disk.
        if not memory_storage("/dev/shm"):
            raise RuntimeError("chat VM control requires tmpfs")
        with (
            tempfile.TemporaryDirectory(dir=ram or "/tmp", prefix="zentrale-vm-") as directory,
            tempfile.TemporaryDirectory(dir="/dev/shm", prefix="zentrale-control-") as control,
        ):
            os.environ["ZENTRALE_LOCAL_VM_ROOT"] = control
            if ram:
                work = runner.private_directory(ram / "work")
            elif config["chatNetwork"]:
                work = workspace(root, chat, create=True)
            else:
                work = runner.private_directory(Path(directory) / "work")
            execution = dict(
                agentId=chat, projectId="chat",
                workspace=str(work),
                temporaryDirectory=str(runner.private_directory(Path(directory) / "tmp")),
                network=config["chatNetwork"], protocolIO=True, command=command,
                tty=interactive, terminalProtocol=interactive,
            )
            if gateway:
                execution["gatewayRelay"] = str(HERE / "network.py")
                execution["gateway"] = gateway
                execution["gatewayProxy"] = proxy
            state = runner.validate_execution(execution, private_root=ram)
            scope = runner.scope_directory(state, execution)
            try:
                invocation = runner.stage(state, execution, config, kernel)
                return runner.run_invocation(invocation)
            finally:
                runner.stop_session(scope)


def stop(signum, _frame):
    raise SystemExit(128 + signum)


if __name__ == "__main__":
    for sig in (signal.SIGHUP, signal.SIGTERM):
        signal.signal(sig, stop)
    if sys.argv[1:2] == ["import-workspace"] and len(sys.argv) == 4:
        import_workspace(*sys.argv[2:])
        sys.exit(0)
    if sys.argv[1:2] == ["setup"] and len(sys.argv) == 3:
        sys.exit(serve("setup", "0" * 64, sys.argv[2]))
    if sys.argv[1:2] == ["local"] and len(sys.argv) >= 5:
        _, _, action, chat, ram, *arguments = sys.argv
        selection = "cpu"
        local = True
    else:
        _, action, chat, selection, *arguments = sys.argv
        local = False
        ram = "-"
    lease_owner = None
    if action == "sizes" and not local and selection == "cpu" and not arguments:
        sys.exit(sizes(chat))
    if action == "private-lease" and not local and not arguments:
        sys.exit(private_lease(chat))
    if action in ("private-serve", "private-terminal") and not local:
        if not re.fullmatch("[0-9a-f]{64}", chat):
            raise ValueError("invalid private guest scope")
        ram = Path("/dev/shm") / f"zentrale-private-{chat}"
        runner.private_directory(ram, create=False)
        lease_owner = (ram / "owner").read_text()
        if not runner.alive(lease_owner):
            raise ValueError("private guest lease expired")
        action = action.removeprefix("private-")
    if len(arguments) not in (0, 2):
        raise ValueError("invalid guest gateway arguments")
    config = network.gateway(*arguments, local=local) if arguments else None
    try:
        sys.exit(serve(action, chat, selection, config, arguments[0] if config else None,
                       ram=ram if ram != "-" else None, lease_owner=lease_owner))
    finally:
        if config and not local:
            Path(arguments[0]).unlink(missing_ok=True)
