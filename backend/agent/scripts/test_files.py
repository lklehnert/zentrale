"""Verify actual file snapshots, bounded patches and path confinement."""

import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import files


class FileChangeTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = self.directory.name
        self.filename = os.path.join(self.root, "example.py")

    def change(self, before=None, after=None):
        def snapshot(data):
            return files.text_snapshot(data or b"", exists=data is not None)

        return files.file_change(self.filename, snapshot(before), snapshot(after), self.root)

    def test_create_modify_unchanged_and_delete(self):
        before = b"before\ncontext\n"
        after = b"after\ncontext\n"
        created = self.change(after=before)
        self.assertEqual((created["kind"], created["added"], created["removed"]), ("created", 2, 0))
        self.assertIn("--- /dev/null\n+++ b/example.py\n", created["patch"])

        modified = self.change(before, after)
        self.assertIn("-before\n+after\n context\n", modified["patch"])
        self.assertEqual((modified["kind"], modified["added"], modified["removed"]), ("modified", 1, 1))
        self.assertEqual(self.change(after, after)["kind"], "unchanged")

        deleted = self.change(before=after)
        self.assertEqual((deleted["kind"], deleted["added"], deleted["removed"]), ("deleted", 0, 2))
        self.assertIn("+++ /dev/null", deleted["patch"])

    def test_no_final_newline_and_header_like_content(self):
        changed = self.change(b"old", b"++new")
        self.assertEqual((changed["added"], changed["removed"]), (1, 1))
        self.assertEqual(changed["patch"].count("\\ No newline at end of file"), 2)

    def test_binary_and_large_snapshots_report_why_no_diff_is_available(self):
        for data, notice in [
            (b"\x00binary", "binary"),
            (b"\xff", "binary"),
            (b"x" * (files.MAX_DIFF_INPUT + 1), "too_large"),
        ]:
            with self.subTest(notice=notice):
                change = self.change(after=data)
                self.assertEqual(change["notice"], notice)
                self.assertEqual(change["patch"], "")

    def test_patch_limit_keeps_counts_for_the_whole_change(self):
        change = self.change(after=b"line\n" * 1200)
        self.assertTrue(change["truncated"])
        self.assertEqual(change["added"], 1200)
        self.assertLessEqual(len(change["patch"].splitlines()), files.MAX_PATCH_LINES)

    def test_read_rejects_symlink_outside_workspace(self):
        with tempfile.TemporaryDirectory() as outside:
            Path(outside, "file").write_text("outside")
            os.symlink(outside, os.path.join(self.root, "escape"))
            arguments = ["files.py", self.root, self.root, "escape/file", "read_file", "-"]
            with (
                patch.object(sys, "argv", arguments),
                self.assertRaisesRegex(files.ToolInputError, "path leaves the project"),
            ):
                files.main()

    def test_line_ranges_keep_the_full_file_digest_and_exact_content(self):
        content = "first\nGrüße 🦊\nthird\n".encode()
        Path(self.filename).write_bytes(content)
        full = files.read_file(self.filename)
        page = files.read_file(self.filename, {"offset": 2, "limit": 1})
        self.assertEqual(page["content"], "Grüße 🦊\n")
        self.assertEqual(page["sha256"], full["sha256"])
        self.assertEqual(
            (page["offset"], page["totalLines"], page["hasMore"]), (2, 3, True)
        )
        self.assertFalse(
            files.read_file(self.filename, {"offset": 3, "limit": 1})["hasMore"]
        )

    def test_special_files_cannot_block_reads(self):
        os.mkfifo(self.filename)
        with self.assertRaisesRegex(files.ToolInputError, "regular file"):
            files.read_file(self.filename)

    def test_read_rejects_fifo_replacing_a_regular_path_before_open(self):
        Path(self.filename).write_bytes(b"original")
        original_open = os.open

        def replace_then_open(filename, flags):
            os.unlink(filename)
            os.mkfifo(filename)
            return original_open(filename, flags)

        with patch.object(files.os, "open", side_effect=replace_then_open):
            with self.assertRaisesRegex(files.ToolInputError, "regular file"):
                files.read_file(self.filename)


if __name__ == "__main__":
    unittest.main()
