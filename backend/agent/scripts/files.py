"""Fixed remote file operations; never interpret caller input as Python code."""

import errno
import hashlib
import json
import os
import stat
import sys

class ToolInputError(ValueError):
    """An explicitly validated, expected tool-input failure, not a Python bug."""


def run_cli(operation):
    """Report known failures to Go's decodeFileResult; preserve internal bugs.

    Exit zero means helper transport success. The private error envelope is
    converted into a tool error by the Go wrapper, never into a success result.
    """
    try:
        operation()
        return
    except ToolInputError as failure:
        code, message = "invalid_input", str(failure)
    except OSError as failure:
        expected = {
            errno.ENOENT: "path not found",
            errno.ENOTDIR: "a path component is not a directory",
            errno.EISDIR: "expected a file, found a directory",
            errno.EEXIST: "path already exists",
            errno.EACCES: "permission denied",
            errno.EPERM: "operation not permitted",
            errno.EROFS: "read-only filesystem",
            errno.ENOSPC: "no space left on device",
            errno.EDQUOT: "storage quota exceeded",
            errno.ENAMETOOLONG: "path is too long",
            errno.ELOOP: "too many symbolic links",
            errno.EIO: "filesystem I/O error",
        }
        if failure.errno not in expected:
            raise
        code = errno.errorcode[failure.errno]
        message = expected[failure.errno]
        if failure.filename:
            message += ": " + json.dumps(os.fsdecode(failure.filename))
        if failure.filename2:
            message += " -> " + json.dumps(os.fsdecode(failure.filename2))
    message = message.replace("\r", "\\r").replace("\n", "\\n")
    if len(message) > 800:
        message = message[:797] + "..."
    print(json.dumps({"_toolError": {"code": code, "message": message}}))


def open_regular_file(filename):
    # Opening a FIFO normally blocks before fstat can reject it. O_NONBLOCK
    # also closes that race if a regular path is replaced just before open.
    descriptor = os.open(filename, os.O_RDONLY | os.O_NONBLOCK)
    try:
        mode = os.fstat(descriptor).st_mode
        if stat.S_ISDIR(mode):
            raise IsADirectoryError(errno.EISDIR, "expected a file", filename)
        if not stat.S_ISREG(mode):
            raise ToolInputError("expected a regular file; special files cannot be read")
        source = os.fdopen(descriptor, "rb")
    except BaseException:
        os.close(descriptor)
        raise
    return source


def within(directory, filename):
    return filename == directory or filename.startswith(directory + os.sep)


def read_file(filename, options=None):
    with open_regular_file(filename) as source:
        content = source.read(2 * 1024 * 1024 + 1)
    if len(content) > 2 * 1024 * 1024:
        raise ToolInputError("file exceeds 2 MiB; use a bounded command to inspect it")
    result = {
        "path": filename,
        "content": content.decode("utf-8", errors="replace"),
        "sha256": hashlib.sha256(content).hexdigest(),
    }

    if options:
        offset, limit = options["offset"], options["limit"]
        if (
            not isinstance(offset, int)
            or not isinstance(limit, int)
            or offset < 1
            or not 1 <= limit <= 2000
        ):
            raise ToolInputError("invalid file line range")
        lines = result["content"].splitlines(keepends=True)
        result.update(
            content="".join(lines[offset - 1 : offset - 1 + limit]),
            offset=offset,
            totalLines=len(lines),
            hasMore=offset - 1 + limit < len(lines),
        )
    return result


def main():
    workspace, temporary_directory, requested_path, action, _, *options = (
        sys.argv[1:]
    )
    if action != "read_file":
        raise ToolInputError("unknown file operation")
    if "\x00" in requested_path:
        raise ToolInputError("file path contains a NUL character")
    workspace = os.path.realpath(workspace)
    temporary_directory = os.path.realpath(temporary_directory)
    filename = os.path.realpath(
        requested_path
        if os.path.isabs(requested_path)
        else os.path.join(workspace, requested_path)
    )
    if not any(within(root, filename) for root in (workspace, temporary_directory)):
        raise ToolInputError("path leaves the project and its managed temporary directory")
    try:
        read_options = json.loads(options[0]) if options else None
    except json.JSONDecodeError as failure:
        raise ToolInputError("invalid file line options JSON") from failure
    print(json.dumps(read_file(filename, read_options)))


if __name__ == "__main__":
    run_cli(main)
