"""Prepare the pinned read-only VS Code runtime for a chat VM."""

import fcntl
import hashlib
import json
import os
import platform
import shutil
import stat
import tarfile
import tempfile
import urllib.request
import zipfile


def server_platform():
    architecture = {
        "x86_64": "x64",
        "amd64": "x64",
        "aarch64": "arm64",
        "arm64": "arm64",
    }.get(platform.machine().lower())
    system = {"Linux": "linux", "Darwin": "darwin"}.get(platform.system())
    if not architecture or not system:
        raise RuntimeError("VS Code remote agent requires 64-bit Linux or macOS")
    if system == "darwin" and architecture == "x64":
        return "server-darwin"
    return "server-" + system + "-" + architecture


def archive_path(directory, name):
    """Strip the enclosing distribution folder and confine every extracted path."""
    parts = name.replace("\\", "/").split("/", 1)
    if len(parts) == 1 or not parts[1]:
        return None
    relative = parts[1]
    target = os.path.abspath(os.path.join(directory, relative))
    if relative.startswith("/") or os.path.commonpath([directory, target]) != directory:
        raise RuntimeError("Remote agent archive contains an invalid path")
    return target


def extract_server(archive, directory):
    links = []
    total = 0

    def extract(name, size, mode, source, link=None):
        nonlocal total
        target = archive_path(directory, name)
        if target is None:
            return
        if link is not None:
            destination = os.path.abspath(os.path.join(os.path.dirname(target), link))
            if (
                os.path.isabs(link)
                or os.path.commonpath([directory, destination]) != directory
            ):
                raise RuntimeError("Remote agent archive contains an external link")
            links.append((target, link))
            return
        if source is None:
            os.makedirs(target, mode=0o700, exist_ok=True)
            return
        total += size
        if size < 0 or total > 1024 * 1024 * 1024:
            raise RuntimeError("Remote agent archive expands beyond the size limit")
        os.makedirs(os.path.dirname(target), mode=0o700, exist_ok=True)
        with source, open(target, "xb") as output:
            shutil.copyfileobj(source, output)
        os.chmod(target, 0o700 if mode & 0o111 else 0o600)

    if zipfile.is_zipfile(archive):
        with zipfile.ZipFile(archive) as bundle:
            for entry in bundle.infolist():
                mode = entry.external_attr >> 16
                if stat.S_ISLNK(mode):
                    extract(
                        entry.filename,
                        0,
                        mode,
                        None,
                        bundle.read(entry).decode("utf-8"),
                    )
                else:
                    extract(
                        entry.filename,
                        entry.file_size,
                        mode,
                        None if entry.is_dir() else bundle.open(entry),
                    )
    else:
        with tarfile.open(archive, "r:gz") as bundle:
            for entry in bundle:
                if entry.issym():
                    extract(entry.name, 0, entry.mode, None, entry.linkname)
                elif entry.isdir() or entry.isfile():
                    extract(
                        entry.name,
                        entry.size,
                        entry.mode,
                        bundle.extractfile(entry) if entry.isfile() else None,
                    )
                else:
                    raise RuntimeError(
                        "Remote agent archive contains an unsupported special file"
                    )

    # Deferred links prevent a later archive member from writing through one.
    for target, destination in links:
        parent = os.path.realpath(os.path.dirname(target))
        if os.path.commonpath([directory, parent]) != directory:
            raise RuntimeError(
                "Remote agent archive link parent leaves the installation"
            )
        os.makedirs(os.path.dirname(target), mode=0o700, exist_ok=True)
        os.symlink(destination, target)
    for target, _ in links:
        if os.path.commonpath([directory, os.path.realpath(target)]) != directory:
            raise RuntimeError("Remote agent archive link leaves the installation")


def install_server(release):
    target = server_platform()
    distribution = release["servers"].get(target)
    if not distribution:
        raise RuntimeError("No matching remote agent for " + target)

    cache_root = os.environ.get(
        "ZENTRALE_VSCODE_SERVER_CACHE",
        os.path.expanduser("~/.cache/zentrale/vscode-server"),
    )
    cache = os.path.join(cache_root, release["commit"], target)
    os.makedirs(cache, mode=0o700, exist_ok=True)
    installed = os.path.join(cache, "server")
    binary = os.path.join(installed, "bin", "code-server")
    with open(os.path.join(cache, "install.lock"), "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if os.path.isfile(binary) and os.access(binary, os.X_OK):
            return binary
        print("Preparing the VS Code remote agent on the SSH machine…", flush=True)
        with tempfile.TemporaryDirectory(prefix="download-", dir=cache) as download:
            archive = os.path.join(download, "server.archive")
            digest = hashlib.sha256()
            with (
                urllib.request.urlopen(distribution["url"], timeout=60) as response,
                open(archive, "wb") as output,
            ):
                total = 0
                while True:
                    chunk = response.read(1024 * 1024)
                    if not chunk:
                        break
                    total += len(chunk)
                    if total > 512 * 1024 * 1024:
                        raise RuntimeError(
                            "Remote agent download exceeds the size limit"
                        )
                    digest.update(chunk)
                    output.write(chunk)
            if digest.hexdigest() != distribution["sha256"]:
                raise RuntimeError("VS Code remote agent checksum mismatch")

            extracted = os.path.join(download, "server")
            os.makedirs(extracted, mode=0o700)
            extract_server(archive, extracted)
            with open(os.path.join(extracted, "product.json")) as source:
                if json.load(source).get("commit") != release["commit"]:
                    raise RuntimeError(
                        "VS Code workbench and remote agent versions differ"
                    )
            if not os.path.isfile(os.path.join(extracted, "bin", "code-server")):
                raise RuntimeError("Remote agent archive has no executable")
            if os.path.exists(installed):
                shutil.rmtree(installed)
            os.rename(extracted, installed)
    return binary
