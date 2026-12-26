"""Bootstrap tests use a local stand-in executable, without a VS Code download."""

import contextlib
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import stat
import tarfile
import tempfile
import unittest
from unittest.mock import patch


SCRIPT = Path(__file__).with_name("editor.py")
specification = importlib.util.spec_from_file_location("remote_editor", SCRIPT)
editor = importlib.util.module_from_spec(specification)
specification.loader.exec_module(editor)


class EditorBootstrapTests(unittest.TestCase):
    def test_published_server_archive(self):
        archive = os.environ.get("ZENTRALE_VSCODE_SERVER_ARCHIVE")
        if not archive:
            self.skipTest(
                "set ZENTRALE_VSCODE_SERVER_ARCHIVE for the published archive test"
            )
        release = json.loads(
            (SCRIPT.parents[2] / "vscode" / "release.json").read_text()
        )
        with open(archive, "rb") as source:
            digest = hashlib.sha256()
            for chunk in iter(lambda: source.read(1024 * 1024), b""):
                digest.update(chunk)
            self.assertEqual(
                digest.hexdigest(),
                release["servers"][editor.server_platform()]["sha256"],
            )
        with tempfile.TemporaryDirectory() as directory:
            editor.extract_server(archive, directory)
            product = json.loads((Path(directory) / "product.json").read_text())
            self.assertEqual(product["commit"], release["commit"])
            self.assertTrue(os.access(Path(directory) / "bin" / "code-server", os.X_OK))

    def test_pinned_agent_is_verified_and_installed_atomically(self):
        archive = io.BytesIO()
        content = b"#!/bin/sh\nexit 0\n"
        with tarfile.open(fileobj=archive, mode="w:gz") as bundle:
            for name, data, mode in [
                ("server/bin/code-server", content, 0o700),
                ("server/product.json", b'{"commit":"test-commit"}', 0o600),
            ]:
                entry = tarfile.TarInfo(name)
                entry.size, entry.mode = len(data), mode
                bundle.addfile(entry, io.BytesIO(data))
        release = {
            "commit": "test-commit",
            "servers": {
                "server-linux-arm64": {
                    "url": "https://example.test/agent.tar.gz",
                    "sha256": hashlib.sha256(archive.getvalue()).hexdigest(),
                }
            },
        }
        with tempfile.TemporaryDirectory() as directory:
            cache = str(Path(directory) / "cache")
            with (
                patch.dict(editor.os.environ, {"ZENTRALE_VSCODE_SERVER_CACHE": cache}),
                patch.object(editor.platform, "system", return_value="Linux"),
                patch.object(editor.platform, "machine", return_value="aarch64"),
                patch.object(
                    editor.urllib.request,
                    "urlopen",
                    return_value=io.BytesIO(archive.getvalue()),
                ) as download,
                contextlib.redirect_stdout(io.StringIO()),
            ):
                binary = editor.install_server(release)
                self.assertEqual(binary, editor.install_server(release))
                download.assert_called_once_with(
                    "https://example.test/agent.tar.gz", timeout=60
                )
                self.assertEqual(stat.S_IMODE(os.stat(binary).st_mode), 0o700)
                self.assertEqual(Path(binary).read_bytes(), content)

    def test_archive_cannot_escape_installation_directory(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name, link in [
                ("server/../../outside", None),
                ("server/link", "../../outside"),
            ]:
                archive = root / "server.tar.gz"
                with tarfile.open(archive, "w:gz") as bundle:
                    entry = tarfile.TarInfo(name)
                    if link:
                        entry.type, entry.linkname = tarfile.SYMTYPE, link
                    bundle.addfile(entry)
                with self.assertRaises(RuntimeError):
                    editor.extract_server(archive, str(root / "installation"))
                self.assertFalse((root / "outside").exists())
