"""Install the pinned VS Code web workbench into the image."""

import hashlib
import json
from pathlib import Path
import sys
import tarfile
import tempfile
import urllib.request


release = json.loads(Path(sys.argv[1]).read_text())["web"]
destination = Path(sys.argv[2])
destination.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryFile() as archive:
    digest = hashlib.sha256()
    with urllib.request.urlopen(release["url"], timeout=90) as response:
        remaining = 512 * 1024 * 1024
        while chunk := response.read(1024 * 1024):
            remaining -= len(chunk)
            if remaining < 0:
                raise ValueError("VS Code workbench download is too large")
            archive.write(chunk)
            digest.update(chunk)
    if digest.hexdigest() != release["sha256"]:
        raise ValueError("VS Code workbench checksum mismatch")
    archive.seek(0)
    with tarfile.open(fileobj=archive, mode="r:gz") as source:
        for member in source:
            _, _, member.name = member.name.partition("/")
            if not member.name:
                continue
            if not (member.isfile() or member.isdir()):
                raise ValueError("unexpected file type in VS Code workbench")
            source.extract(member, path=destination, filter="data")
if not (destination / "out/vs/workbench/workbench.web.main.internal.js").is_file():
    raise ValueError("VS Code workbench is incomplete")
