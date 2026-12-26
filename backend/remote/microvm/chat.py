"""SSH entry point for one leased Goose guest. Only fixed commands cross into Fedora."""

import json
import os
from pathlib import Path
import re
import signal
import socket
import sys
import tempfile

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
        for name in ("init", "guest", "streams", "terminal", "vfio", "nvidia")
    }
    return dict(
        sources, release=json.loads((HERE / "release.json").read_text()),
        runnerHash="chat-v1", workerDirectory=str(HERE.parent),
        buildImage=(HERE / "image.sh").read_text(),
        pool=True, gpu=selection != "cpu", gpuDevices=devices,
    )


def serve(action, chat, selection):
    if action not in ("setup", "preflight", "check", "serve") or not re.fullmatch("[0-9a-f]{64}", chat):
        raise ValueError("invalid worker request")
    os.umask(0o077)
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
    if action == "check":
        command = (
            "set -e\n"
            "for tool in curl rg find git python3; do \"$tool\" --version >/dev/null; done\n"
            "exec /opt/zentrale/worker/zentrale -check-goose"
        )
        if config.get("gpuBackend") == "nvidia":
            test = (HERE / "check_cuda.py").read_text()
            command = f"set -e\npython3 -I - <<'CUDA'\n{test}\nCUDA\n{command}"
    # Bootstrap uses the network, before the chat or its worker is attached.
    # Only verified runtime assets and the clean base image outlive this lease.
    root = Path(os.environ.get("ZENTRALE_LOCAL_VM_ROOT", f"/var/tmp/zentrale-worker-{os.getuid()}"))
    cache = runner.private_directory(runner.private_directory(root) / "runtime")
    if action == "setup":
        _, image, _ = runner.ensure_ready(cache, config, kernel)
        print(image)
        return 0
    with socket.socket(socket.AF_UNIX) as lease:
        lease.bind(f"\0zentrale-{os.getuid()}-{chat}")
        os.environ["ZENTRALE_PRIVATE_OWNER"] = json.dumps(runner.process_reference())
        os.environ["ZENTRALE_PRIVATE_BASE_CACHE"] = str(cache)
        with tempfile.TemporaryDirectory(dir="/tmp", prefix="zentrale-vm-") as directory:
            os.environ["ZENTRALE_LOCAL_VM_ROOT"] = directory
            execution = dict(
                agentId=chat, projectId="chat",
                workspace=str(runner.private_directory(Path(directory) / "work")),
                temporaryDirectory=str(runner.private_directory(Path(directory) / "tmp")),
                network=False, protocolIO=True, command=command,
            )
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
    sys.exit(serve(*sys.argv[1:]))
