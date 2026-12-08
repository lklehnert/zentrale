"""Verify bounded remote reads and path confinement."""

import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import files


class FileReadTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = self.directory.name
        self.filename = os.path.join(self.root, "example.py")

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
