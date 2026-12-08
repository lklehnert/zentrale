"""Exercise the exact embedded Python CLI protocols in real subprocesses."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parent
FILES = (SCRIPTS / "files.py").read_text()
class ToolCLITests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)

    def read(self, path, inject="", options="null"):
        source = FILES
        if inject:
            marker = 'if __name__ == "__main__":'
            before, after = source.rsplit(marker, 1)
            source = before + inject + "\n" + marker + after
        return subprocess.run(
            [sys.executable, "-I", "-c", source, str(self.root),
             str(self.root / "tmp"), path, "read_file", "-", options],
            capture_output=True, timeout=5,
        )

    def expected_error(self, process, code, message):
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(process.stderr, b"")
        result = json.loads(process.stdout)
        self.assertEqual(set(result), {"_toolError"})
        self.assertEqual(result["_toolError"]["code"], code)
        self.assertIn(message, result["_toolError"]["message"])
        self.assertNotIn("Traceback", process.stdout.decode())
        return result["_toolError"]["message"]

    def test_missing_file_or_directory_read_has_concise_path_error(self):
        message = self.expected_error(self.read("missing.txt"), "ENOENT", "path not found")
        self.assertIn("missing.txt", message)
        (self.root / "directory").mkdir()
        self.expected_error(self.read("directory"), "EISDIR", "directory")

    def test_successful_read_keeps_existing_protocol(self):
        (self.root / "one.txt").write_bytes(b"contents\n")
        read = self.read("one.txt")
        self.assertEqual(read.returncode, 0, read.stderr)
        self.assertEqual(read.stderr, b"")
        self.assertEqual(json.loads(read.stdout)["content"], "contents\n")

    def test_invalid_options_and_long_messages_are_bounded(self):
        self.expected_error(self.read("one.txt", options="{"),
                            "invalid_input", "invalid file line options JSON")
        message = self.expected_error(self.read("one.txt", inject=(
            "def read_file(*args):\n raise ToolInputError('long\\n' * 1000)")),
            "invalid_input", "long\\n")
        self.assertLessEqual(len(message), 800)
        self.assertNotIn("\n", message)

    def test_expected_permission_failure_uses_same_subprocess_error_protocol(self):
        # Inject the kernel's EACCES result at the syscall boundary so this
        # assertion also works in CI environments running the test as root.
        inject = "def read_file(*args):\n raise PermissionError(13, 'Permission denied', 'private.txt')"
        self.expected_error(self.read("private.txt", inject=inject),
                            "EACCES", "permission denied")

    def test_unexpected_internal_exceptions_keep_tracebacks_and_nonzero_exit(self):
        for expression in ("ValueError('internal invariant broke')",
                           "OSError(9, 'Bad file descriptor')"):
            with self.subTest(expression=expression):
                process = self.read("one.txt", inject=(
                    "def read_file(*args):\n raise " + expression))
                self.assertNotEqual(process.returncode, 0)
                self.assertEqual(process.stdout, b"")
                self.assertIn(b"Traceback", process.stderr)


if __name__ == "__main__":
    unittest.main()
