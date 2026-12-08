import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from workspace_changes import changes


@unittest.skipUnless(shutil.which("git"), "requires Git")
class WorkspaceChangesTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.repo = Path(directory.name)
        self.git("init", "--quiet")
        (self.repo / "settings.txt").write_text("original\n")
        (self.repo / "removed.txt").write_text("delete me\n")
        self.git("add", ".")
        self.git("-c", "user.name=Test", "-c", "user.email=test@example.test",
                 "commit", "--quiet", "-m", "seed")

    def git(self, *args):
        subprocess.run(["git", *args], cwd=self.repo, check=True, stdout=subprocess.DEVNULL)

    def test_lists_worktree_and_reads_literal_paths_against_head(self):
        settings = self.repo / "settings.txt"
        settings.write_text("staged\n")
        self.git("add", "settings.txt")
        settings.write_text("current\n")
        (self.repo / "removed.txt").unlink()
        added = "notes [draft].txt"
        (self.repo / added).write_text("++ actual new content\n")

        listing = changes(self.repo, ["."], "")
        self.assertEqual(listing["files"], [
            {"path": "removed.txt", "status": " D"},
            {"path": "settings.txt", "status": "MM"},
            {"path": added, "status": "??"},
        ])
        diff = changes(self.repo, ["."], "settings.txt")["diff"]
        self.assertIn("-original\n+current", diff["patch"])
        self.assertNotIn("+staged", diff["patch"])
        self.assertEqual(changes(self.repo, ["."], added)["diff"]["added"], 1)
        self.assertIsNone(changes(self.repo, ["."], "../outside")["diff"])
        self.assertIsNone(changes(self.repo, ["."], ":(glob)*")["diff"])

    def test_git_uses_no_repo_configured_fsmonitor_or_external_diff(self):
        hook = self.repo / "hook"
        hook.write_text("#!/bin/sh\ntouch .ran-hook\n")
        hook.chmod(0o700)
        self.git("config", "core.fsmonitor", os.fspath(hook))
        self.git("config", "diff.external", os.fspath(hook))
        (self.repo / "settings.txt").write_text("updated\n")
        self.assertIn("+updated", changes(self.repo, ["."], "settings.txt")["diff"]["patch"])
        self.assertFalse((self.repo / ".ran-hook").exists())
