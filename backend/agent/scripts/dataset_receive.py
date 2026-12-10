"""Commit a dataset transfer inside the pinned workspace, after its SHA-256 trailer."""
import hashlib
import os
import secrets
import sys

root, relative, limit = sys.argv[1:]
limit = int(limit)
directories = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
parent = os.open(root, directories)
parts = relative.split("/")
temporary = ".zentrale-dataset-" + secrets.token_hex(16)

try:
    for component in parts[:-1]:
        child = os.open(component, directories, dir_fd=parent)
        os.close(parent)
        parent = child
    descriptor = os.open(
        temporary, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600, dir_fd=parent
    )
    try:
        digest = hashlib.sha256()
        tail = b""
        size = 0
        with os.fdopen(descriptor, "wb") as target:
            for chunk in iter(lambda: sys.stdin.buffer.read(65536), b""):
                data = tail + chunk
                content, tail = data[:-32], data[-32:]
                size += len(content)
                if size > limit:
                    raise ValueError("dataset file exceeds the download size limit")
                target.write(content)
                digest.update(content)
        if tail != digest.digest():
            raise ValueError("dataset transfer interrupted")
        os.link(temporary, parts[-1], src_dir_fd=parent, dst_dir_fd=parent, follow_symlinks=False)
        print("stored", flush=True)
    finally:
        os.unlink(temporary, dir_fd=parent)
finally:
    os.close(parent)
