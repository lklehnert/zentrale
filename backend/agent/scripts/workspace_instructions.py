"""Read only local instructions on the path from the workspace to a directory."""

import errno
import os
import stat

from zentrale_files import ToolInputError

DIRECTORY = os.O_PATH | os.O_DIRECTORY | os.O_NOFOLLOW
INSTRUCTION_NAMES = ("AGENTS.override.md", "AGENTS.md")


def file_prefix(directory, name, budget):
    try:
        inode = os.open(name, os.O_PATH | os.O_NOFOLLOW, dir_fd=directory)
    except FileNotFoundError:
        return None
    try:
        if not stat.S_ISREG(os.fstat(inode).st_mode):
            return None
        with open("/proc/self/fd/" + str(inode), "rb") as source:
            return source.read(budget + 1)
    finally:
        os.close(inode)


def directory_instructions(directory, relative, budget):
    for name in INSTRUCTION_NAMES:
        data = file_prefix(directory, name, budget)
        if data is None:
            continue
        truncated = len(data) > budget
        try:
            # Avoid splitting a UTF-8 character at the budget boundary.
            text = data[:budget].decode("utf-8", "ignore" if truncated else "strict")
        except UnicodeDecodeError:
            continue
        if "\x00" not in text and text.strip():
            path = relative + "/" + name if relative else name
            return {"path": path, "text": text, "truncated": truncated}, len(data[:budget])
    return None, 0


def workspace_instructions(root, relative, budget):
    if not isinstance(relative, str) or len(relative.encode("utf-8")) > 512:
        raise ToolInputError("invalid project-relative directory")
    parts = [] if relative == "." else relative.split("/")
    if len(parts) > 24 or any(part in ("", ".", "..") for part in parts):
        raise ToolInputError("directory must stay inside the project workspace")
    if type(budget) is not int or not 1 <= budget <= 8192:
        raise ToolInputError("invalid project instruction byte budget")

    documents, visited = [], []
    descriptor = os.open(root, DIRECTORY)
    try:
        for index in range(len(parts) + 1):
            if index:
                try:
                    child = os.open(parts[index - 1], DIRECTORY, dir_fd=descriptor)
                except OSError as failure:
                    if failure.errno not in (errno.ENOENT, errno.ENOTDIR, errno.ELOOP):
                        raise
                    return {"documents": documents, "complete": False, "unavailableDirectory": "/".join(visited + [parts[index - 1]])}
                os.close(descriptor)
                descriptor = child
                visited.append(parts[index - 1])
            if budget == 0:
                return {"documents": documents, "complete": False}

            document, used = directory_instructions(descriptor, "/".join(visited), budget)
            if document is not None:
                documents.append(document)
                budget -= used
                if document["truncated"]:
                    return {"documents": documents, "complete": False}
        return {"documents": documents, "complete": True}
    finally:
        os.close(descriptor)
