"""SSH entry point for one leased Goose guest. Only fixed commands cross into Fedora."""

import json
import os
from pathlib import Path
import re
import signal
import shutil
import socket
import subprocess
import sys
import tempfile

import network
import runner


HERE = Path(__file__).resolve().parent


def configuration(selection):
    devices = [] if selection in ("cpu", "gpu") else selection.split(",")
    if len(devices) > 16 or len(set(devices)) != len(devices) or any(
        not re.fullmatch(r"[a-f0-9]{4}:[a-f0-9]{2}:[01][a-f0-9]\.[0-7]", device)
        for device in devices
    ):
        raise ValueError("invalid GPU selection")
    sources = {
        name: (HERE / (name + ".py")).read_text()
        for name in ("init", "guest", "network", "streams", "terminal", "vfio", "nvidia")
    }
    return dict(
        sources, release=json.loads((HERE / "release.json").read_text()),
        runnerHash="chat-v1", workerDirectory=str(HERE.parent),
        buildImage=(HERE / "image.sh").read_text(),
        pool=True, gpu=selection != "cpu", gpuDevices=devices,
    )


def workspace(root, chat, *, create=False):
    base = runner.private_directory(root / "workspaces", create=create)
    return runner.private_directory(base / chat, create=create)


def storage(action, root, chat):
    try:
        path = workspace(root, chat)
    except FileNotFoundError:
        print(json.dumps({"bytes": 0, "exists": False}))
        return 0
    if action == "clear":
        shutil.rmtree(path)
        print(json.dumps({"bytes": 0, "exists": False}))
    else:
        size = subprocess.check_output(
            ["/usr/bin/du", "-sx", "--block-size=1", "--", path], timeout=30
        ).split(None, 1)[0]
        print(json.dumps({"bytes": int(size), "exists": True}))
    return 0


def memory_storage(path):
    return subprocess.check_output(
        ["/usr/bin/stat", "-f", "-c", "%T", path], timeout=4
    ).strip() == b"tmpfs"


def swap_disabled():
    return (
        len(Path("/proc/swaps").read_text().splitlines()) == 1
        or Path("/sys/fs/cgroup/memory.swap.max").read_text().strip() == "0"
    )


def serve(action, chat, selection, gateway=None, proxy=None, ram=None):
    if action not in ("setup", "preflight", "check", "serve", "terminal", "usage", "clear") or not re.fullmatch("[0-9a-f]{64}", chat):
        raise ValueError("invalid worker request")
    os.umask(0o077)
    if ram:
        ram = Path(ram)
        if (ram != Path("/zentrale-private", chat) or not gateway
                or not swap_disabled() or not memory_storage(ram)):
            raise ValueError("private VM requires anonymous memory storage and a protected route")
        runner.private_directory(ram, create=False)
    root = Path(os.environ.get("ZENTRALE_LOCAL_VM_ROOT", f"/var/tmp/zentrale-worker-{os.getuid()}"))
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
        binary = HERE.parent / "zentrale"
        os.environ["ZENTRALE_GOOSE_BINARY"] = str(HERE.parent / "goose")
        os.execl(binary, str(binary), "-check-goose")
    command = "exec /opt/zentrale/worker/zentrale -goose-worker-v1"
    interactive = action == "terminal"
    config["chatNetwork"] = action in ("serve", "terminal")
    if interactive:
        command = "exec /bin/bash --noprofile --norc -i"
    elif action == "check":
        command = (
            "set -e\n"
            "for tool in curl rg find git python3; do \"$tool\" --version >/dev/null; done\n"
            "exec /opt/zentrale/worker/zentrale -check-goose"
        )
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
                execution["gateway"] = gateway
                execution["gatewayProxy"] = proxy
                execution["gatewayRelay"] = str(HERE / "network.py")
            state = runner.validate_execution(execution)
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
    if sys.argv[1:2] == ["setup"] and len(sys.argv) == 3:
        sys.exit(serve("setup", "0" * 64, sys.argv[2]))
    if sys.argv[1:2] == ["local"] and len(sys.argv) in (5, 7):
        _, _, action, chat, ram, *arguments = sys.argv
        if action not in ("serve", "terminal"):
            raise ValueError("invalid local guest action")
        config = network.gateway(*arguments, local=True) if arguments else None
        sys.exit(serve(action, chat, "cpu", config, arguments[0] if config else None,
                       ram=ram if ram != "-" else None))
    if len(sys.argv) == 6 and sys.argv[1] in ("serve", "terminal"):
        endpoint = sys.argv[4]
        gateway = network.gateway(endpoint, sys.argv[5])
        try:
            sys.exit(serve(*sys.argv[1:4], gateway, endpoint))
        finally:
            Path(endpoint).unlink(missing_ok=True)
    sys.exit(serve(*sys.argv[1:]))
