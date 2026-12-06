"""Exercise the exact embedded Python CLI protocols in real subprocesses."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parent
FILES = (SCRIPTS / "files.py").read_text()
PATCH = (
    "import sys, types\n"
    "file_helpers = types.ModuleType('zentrale_files')\n"
    "exec(" + repr(FILES) + ", file_helpers.__dict__)\n"
    "sys.modules['zentrale_files'] = file_helpers\n"
    + (SCRIPTS / "patch.py").read_text()
)


class ToolCLITests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)

    def invoke(self, source, arguments, data=b"", inject=""):
        if inject:
            marker = 'if __name__ == "__main__":'
            # Patch CLI embeds files.py as a quoted library; inject only at
            # the final entry point, never inside that embedded source string.
            before, after = source.rsplit(marker, 1)
            source = before + inject + "\n" + marker + after
        return subprocess.run(
            [sys.executable, "-I", "-c", source, str(self.root),
             str(self.root / "tmp"), *arguments],
            input=data, capture_output=True, timeout=5,
        )

    def read(self, path, inject="", options="null"):
        return self.invoke(FILES, [path, "read_file", "-", options], inject=inject)

    def patch(self, body, inject=""):
        data = body if isinstance(body, bytes) else (
            "*** Begin Patch\n" + body + "*** End Patch\n"
        ).encode()
        return self.invoke(PATCH, [], data, inject)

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

    def test_patch_context_or_missing_target_does_not_apply_prior_valid_change(self):
        (self.root / "one.txt").write_text("one\n")
        (self.root / "two.txt").write_text("two\n")
        for target, old, expected in (("two.txt", "outdated", "context did not match"),
                                      ("missing.txt", "missing", "target does not exist")):
            with self.subTest(target=target):
                message = self.expected_error(self.patch(
                    "*** Update File: one.txt\n@@\n-one\n+changed\n"
                    f"*** Update File: {target}\n@@\n-{old}\n+new\n"),
                    "invalid_input", expected)
                self.assertIn(target, message)
                self.assertEqual((self.root / "one.txt").read_text(), "one\n")
                self.assertEqual((self.root / "two.txt").read_text(), "two\n")
                self.assertEqual(len(list(self.root.iterdir())), 2)

    def test_patch_encoding_and_validation_errors_remain_short(self):
        (self.root / "binary.txt").write_bytes(b"\xff\n")
        self.expected_error(self.patch("*** Update File: binary.txt\n@@\n-old\n+new\n"),
                            "invalid_input", "not valid UTF-8")
        self.expected_error(self.patch(b"\xff"), "invalid_input", "input must be valid UTF-8")
        self.expected_error(self.patch(b"not a patch"), "invalid_input", "must start with")
        self.assertEqual((self.root / "binary.txt").read_bytes(), b"\xff\n")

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

    def test_patch_write_failure_restores_originals_and_reports_operational_error(self):
        for name in ("one.txt", "two.txt"):
            (self.root / name).write_text(name + "\n")
        inject = (
            "original_replace = os.replace\nreplace_calls = 0\n"
            "def replace_once(source, destination):\n"
            " global replace_calls\n replace_calls += 1\n"
            " if replace_calls == 2:\n  raise PermissionError(13, 'Permission denied', destination)\n"
            " return original_replace(source, destination)\n"
            "os.replace = replace_once"
        )
        self.expected_error(self.patch(
            "*** Update File: one.txt\n@@\n-one.txt\n+changed\n"
            "*** Update File: two.txt\n@@\n-two.txt\n+changed\n", inject),
            "EACCES", "original files were restored")
        for name in ("one.txt", "two.txt"):
            self.assertEqual((self.root / name).read_text(), name + "\n")
        self.assertEqual(len(list(self.root.iterdir())), 2)

    def test_unexpected_internal_exceptions_keep_tracebacks_and_nonzero_exit(self):
        for expression in ("ValueError('internal invariant broke')",
                           "OSError(9, 'Bad file descriptor')"):
            with self.subTest(expression=expression):
                process = self.read("one.txt", inject=(
                    "def read_file(*args):\n raise " + expression))
                self.assertNotEqual(process.returncode, 0)
                self.assertEqual(process.stdout, b"")
                self.assertIn(b"Traceback", process.stderr)
        (self.root / "one.txt").write_text("one\n")
        process = self.patch("*** Update File: one.txt\n@@\n-one\n+new\n",
                             "def updated_content(*args):\n return 1 / 0")
        self.assertNotEqual(process.returncode, 0)
        self.assertIn(b"ZeroDivisionError", process.stderr)
        self.assertIn(b"Traceback", process.stderr)
        self.assertEqual((self.root / "one.txt").read_text(), "one\n")


if __name__ == "__main__":
    unittest.main()
