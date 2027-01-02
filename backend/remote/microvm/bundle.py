"""Build the read-only chat VM assets. Used only in Docker build stages."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile

import chat
import runner


def boot_files(target, release):
    with tempfile.TemporaryDirectory() as work:
        cache = Path(work)
        resolved = runner.resolve_alpine_release(cache, release)
        kernel = runner.install_kernel(cache, resolved["kernel"])
        runtime = runner.install_runtime(cache, resolved)
        config = (kernel.parent / ("config-" + resolved["kernel"]["version"])).read_text()
        if "CONFIG_SQUASHFS_ZSTD=y" not in config.splitlines():
            raise RuntimeError("guest kernel lacks SquashFS Zstd support")
        target.mkdir(parents=True)
        kernel.parent.parent.rename(target / "kernel")
        runtime.rename(target / "runtime")
        (target / "release.json").write_text(json.dumps(resolved, sort_keys=True))


def pack(target, config):
    worker = target / "zentrale"
    machine = {"x86_64": 62, "aarch64": 183}[config["chatArchitecture"]]
    for binary in (worker, Path("/var/tmp/agent/usr/bin/bash"), target / "runtime/busybox"):
        with binary.open("rb") as stream:
            header = stream.read(20)
        if header[:6] != b"\x7fELF\x02\x01" or int.from_bytes(header[18:20], "little") != machine:
            raise RuntimeError(f"wrong guest architecture for {binary}")
    image = runner.chat_image_path(target, config["release"]["fedora"], config)
    subprocess.run(["sh", str(chat.HERE / "image.sh"), "--pack", worker, image], check=True)
    if image.stat().st_size > 100 * 1024**2:
        raise RuntimeError(f"{image} exceeds the 100 MiB guest image budget")


if __name__ == "__main__":
    action, *architectures = sys.argv[1:]
    for arch in architectures:
        directory = Path("/images", arch)
        configuration = chat.configuration("cpu", architecture=arch)
        if action == "boot":
            boot_files(directory, configuration["release"])
        elif action == "pack":
            pack(directory, configuration)
        else:
            raise ValueError(action)
