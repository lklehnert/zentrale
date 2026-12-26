"""SSH entry point for one leased Goose guest. Only fixed commands cross into Fedora."""

from contextlib import nullcontext, redirect_stdout
import errno
import json
import os
from pathlib import Path
import re
import runpy
import shlex
import signal
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time

import editor_bridge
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
        for name in ("init", "guest", "network", "streams", "terminal", "vfio", "nvidia", "editor_bridge")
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


def watch_editor_connection():
    # The editor exchanges data through its Unix socket. SSH stdin is only
    # the lease, including while its VM or the editor runtime is starting.
    try:
        os.read(0, 1)
    finally:
        os.kill(os.getpid(), signal.SIGTERM)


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


def serve(action, chat, selection, gateway=None, proxy=None, ram=None, editor=None, lease_owner=None):
    if action not in ("setup", "preflight", "check", "serve", "terminal", "editor", "usage", "clear") or not re.fullmatch("[0-9a-f]{64}", chat):
        raise ValueError("invalid worker request")
    os.umask(0o077)
    if ram:
        ram = Path(ram)
        if (ram.parent not in (Path("/zentrale-private"), Path("/dev/shm"))
                or ram.name != f"zentrale-private-{chat}" or not gateway
                or not swap_disabled() or not memory_storage(ram)):
            raise ValueError("private VM requires anonymous memory storage and a protected route")
        ram = runner.private_directory(ram, create=False)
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
    if (action == "editor") != bool(editor):
        raise ValueError("invalid editor request")
    if editor:
        threading.Thread(target=watch_editor_connection, daemon=True).start()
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
    config["chatNetwork"] = action in ("serve", "terminal", "editor")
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
    bridge = nullcontext()
    if editor:
        prefix, nonce = editor
        manifest = json.loads((HERE / "editor.json").read_text())
        os.environ["ZENTRALE_VSCODE_SERVER_CACHE"] = str(cache / "editor")
        with redirect_stdout(sys.stderr):
            installed = runpy.run_path(str(HERE / "editor_install.py"))["install_server"](manifest)
        bridge = editor_bridge.Host("/dev/shm/zentrale-editor-" + nonce)
        command = shlex.join([
            "/usr/bin/python3", "-BsE", "/opt/zentrale/editor-bridge.py", prefix,
        ])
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
            bridge,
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
            if gateway or editor:
                execution["gatewayRelay"] = str(HERE / "network.py")
            if gateway:
                execution["gateway"] = gateway
                execution["gatewayProxy"] = proxy
            if editor:
                execution["editorSocket"] = str(bridge.path / "guest")
                execution["editorDirectory"] = str(Path(installed).parent.parent)
            state = runner.validate_execution(execution, private_root=ram)
            scope = runner.scope_directory(state, execution)
            try:
                invocation = runner.stage(state, execution, config, kernel)
                return runner.run_invocation(invocation, read_stdin=editor is None)
            finally:
                runner.stop_session(scope)


def stop(signum, _frame):
    raise SystemExit(128 + signum)


if __name__ == "__main__":
    for sig in (signal.SIGHUP, signal.SIGTERM):
        signal.signal(sig, stop)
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
    editor = None
    if action == "editor":
        prefix, *arguments = arguments
        match = re.fullmatch(r"/ide/[A-Za-z0-9_-]{1,80}/([a-f0-9]{32})", prefix)
        if not match:
            raise ValueError("invalid editor route")
        editor = (prefix, match[1])
    if len(arguments) not in (0, 2):
        raise ValueError("invalid guest gateway arguments")
    config = network.gateway(*arguments, local=local) if arguments else None
    try:
        sys.exit(serve(action, chat, selection, config, arguments[0] if config else None,
                       ram=ram if ram != "-" else None, editor=editor, lease_owner=lease_owner))
    finally:
        if config and not local:
            Path(arguments[0]).unlink(missing_ok=True)
