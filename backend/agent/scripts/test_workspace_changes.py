import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from workspace_changes import changes


@unittest.skipUnless(shutil.which("git"), "requires Git")
class WorkspaceChangesTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.repo = Path(directory.name)
        self.git("init", "--quiet", "-b", "main")
        self.git("config", "user.name", "Test")
        self.git("config", "user.email", "test@example.test")
        (self.repo / "settings.txt").write_text("original\n")
        (self.repo / "removed.txt").write_text("delete me\n")
        self.git("add", ".")
        self.git("-c", "user.name=Test", "-c", "user.email=test@example.test",
                 "commit", "--quiet", "-m", "seed")

    def git(self, *args):
        subprocess.run(["git", *args], cwd=self.repo, check=True, stdout=subprocess.DEVNULL)

    def test_chat_discovers_only_local_trees_and_forbids_writes(self):
        (self.repo / "settings.txt").write_text("chat edit")
        self.git("init", "--quiet", "-b", "main", "nested")
        (self.repo / "nested" / "new.txt").write_text("nested edit")
        (self.repo / "link").symlink_to(self.repo / "nested", target_is_directory=True)
        listing = changes(self.repo, None, {})
        self.assertEqual([repo["path"] for repo in listing["repositories"]], [".", "nested"])
        self.assertFalse(any(repo["canPush"] for repo in listing["repositories"]))
        diff = changes(self.repo, None, {"path": "nested/new.txt"})["diff"]
        self.assertIn("+nested edit", diff["patch"])
        for action in ("commit", "push"):
            with self.assertRaisesRegex(ValueError, "read-only"):
                changes(self.repo, None, {"action": action})

    def test_lists_worktree_and_reads_literal_paths_against_head(self):
        settings = self.repo / "settings.txt"
        settings.write_text("staged\n")
        self.git("add", "settings.txt")
        settings.write_text("current\n")
        (self.repo / "removed.txt").unlink()
        added = "notes [draft].txt"
        (self.repo / added).write_text("++ actual new content\n")

        listing = changes(self.repo, {".": False}, {})
        self.assertEqual(listing["files"], [
            {"path": "removed.txt", "status": " D", "repository": ".",
             "stats": {"added": 0, "removed": 1}},
            {"path": "settings.txt", "status": "MM", "repository": ".",
             "stats": {"added": 1, "removed": 1}},
            {"path": added, "status": "??", "repository": ".",
             "stats": {"added": 1, "removed": 0}},
        ])
        diff = changes(self.repo, {".": False}, {"path": "settings.txt"})["diff"]
        self.assertIn("-original\n+current", diff["patch"])
        self.assertNotIn("+staged", diff["patch"])
        preferred = changes(self.repo, {".": False}, {"selected": "settings.txt"})
        self.assertEqual(preferred["diffs"][0], diff)
        self.assertEqual(changes(self.repo, {".": False}, {"path": added})["diff"]["added"], 1)
        self.assertIsNone(changes(self.repo, {".": False}, {"path": ":(glob)*"})["diff"])

    def test_initial_diff_batch_keeps_the_file_list_and_prioritizes_selection(self):
        for index in range(12):
            (self.repo / f"notes-{index:02}.txt").write_text(f"note {index}\n")
        with patch("workspace_changes.time.monotonic", return_value=0):
            listing = changes(self.repo, {".": False}, {"selected": "notes-11.txt"})
        self.assertEqual(len(listing["files"]), 12)
        self.assertTrue(all(file["stats"] == {"added": 1, "removed": 0}
                            for file in listing["files"]))
        self.assertEqual(len(listing["diffs"]), 8)
        self.assertEqual(listing["diffs"][0]["path"], "notes-11.txt")
        self.assertFalse(listing["truncated"])

    def test_numstat_covers_large_patches_binary_and_metadata_changes(self):
        self.git("update-index", "--chmod=+x", "settings.txt")
        filename = "new\tlines.txt"
        (self.repo / filename).write_text("a long line of text\n" * 5000)
        (self.repo / "binary.dat").write_bytes(b"\0binary")
        listing = changes(self.repo, {".": False}, {"selected": filename})
        stats = {file["path"]: file["stats"] for file in listing["files"]}
        self.assertEqual(stats["settings.txt"], {"added": 0, "removed": 0})
        self.assertEqual(stats["binary.dat"], {"added": 0, "removed": 0, "binary": True})
        self.assertEqual(stats[filename], {"added": 5000, "removed": 0})
        diff = changes(self.repo, {".": False}, {"path": filename})["diff"]
        self.assertEqual(diff, listing["diffs"][0])
        self.assertEqual(diff["notice"], "worktree_truncated")
        self.assertEqual(diff["added"], 5000)

    def test_file_added_to_a_repository_without_commits(self):
        self.git("checkout", "--orphan", "new")
        filename = "-"
        (self.repo / filename).write_text("text with no ending newline")
        self.git("add", "--", filename)
        listing = changes(self.repo, {".": False}, {"selected": filename})
        entry = next(file for file in listing["files"] if file["path"] == filename)
        self.assertEqual(entry["stats"], {"added": 1, "removed": 0})
        self.assertIn("+text with no ending newline", listing["diffs"][0]["patch"])

    def test_git_uses_no_repo_configured_fsmonitor_or_external_diff(self):
        hook = self.repo / "hook"
        hook.write_text("#!/bin/sh\ntouch .ran-hook\n")
        hook.chmod(0o700)
        self.git("config", "core.fsmonitor", os.fspath(hook))
        self.git("config", "diff.external", os.fspath(hook))
        (self.repo / "settings.txt").write_text("updated\n")
        self.assertIn("+updated", changes(self.repo, {".": False}, {"path": "settings.txt"})["diff"]["patch"])
        self.assertFalse((self.repo / ".ran-hook").exists())

    def test_commits_worktree_and_pushes_the_reviewed_branch(self):
        with tempfile.TemporaryDirectory() as remote:
            self.git("init", "--bare", "--quiet", remote)
            self.git("remote", "add", "origin", remote)
            (self.repo / "settings.txt").write_text("current\n")
            (self.repo / "new file.txt").write_text("new\n")
            self.git("config", "core.excludesFile", str(self.repo / ".git" / "ignore"))
            (self.repo / ".git" / "ignore").write_text("ignored.txt\n")
            (self.repo / "ignored.txt").write_text("ignored\n")

            sources = {".": False}
            listing = changes(self.repo, sources, {})
            repo = listing["repositories"][0]
            self.assertEqual(repo["pushTarget"], "origin/main")
            with self.assertRaisesRegex(ValueError, "branch or push target changed"):
                changes(self.repo, sources, {"action": "commit", "repository": ".",
                                               "revision": "stale", "message": "Stale"})
            updated = changes(self.repo, sources, {"action": "commit", "repository": ".",
                                                    "revision": repo["revision"], "message": "Review changes"})
            self.assertEqual(updated["files"], [])
            tracked = subprocess.check_output(["git", "ls-files"], cwd=self.repo, text=True)
            self.assertIn("new file.txt", tracked)
            self.assertNotIn("ignored.txt", tracked)

            request = {"action": "push", "repository": ".", "revision": updated["repositories"][0]["revision"]}
            with self.assertRaisesRegex(ValueError, "no writable push target"):
                changes(self.repo, {".": True}, request)
            changes(self.repo, sources, request)
            head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=self.repo)
            remote_head = subprocess.check_output(["git", "rev-parse", "refs/heads/main"], cwd=remote)
            self.assertEqual(head, remote_head)
