"""Read only local instructions on the path from the workspace to a directory."""

import errno
import json
import os
import re
import stat
import sys
from itertools import islice

from zentrale_files import ToolInputError, run_cli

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


def project_skill_metadata(root):
    """Return bounded front matter only. Never follow links or read skill scripts."""
    descriptor = os.open(root, DIRECTORY)
    missing = (errno.ENOENT, errno.ENOTDIR, errno.ELOOP)
    try:
        for component in (".agents", "skills"):
            try:
                child = os.open(component, DIRECTORY, dir_fd=descriptor)
            except OSError as failure:
                if failure.errno not in missing:
                    raise
                return [], False
            os.close(descriptor)
            descriptor = child

        with os.scandir("/proc/self/fd/" + str(descriptor)) as entries:
            candidates = list(islice(entries, 129))
        names = sorted(entry.name for entry in candidates[:128]
                       if re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_-]{0,79}", entry.name)
                       and entry.is_dir(follow_symlinks=False))
        result, unscanned = [], len(candidates) > 128
        remaining = 16000
        for name in names:
            try:
                child = os.open(name, DIRECTORY, dir_fd=descriptor)
            except OSError as failure:
                if failure.errno not in missing:
                    raise
                continue
            try:
                data = file_prefix(child, "SKILL.md", 4096)
            finally:
                os.close(child)
            if not data:
                continue
            lines = data.splitlines()
            if lines[0].strip() != b"---":
                continue
            for index in range(1, len(lines)):
                if lines[index] not in (b"---", b"..."):
                    continue
                raw = b"\n".join(lines[1:index])
                front_matter = raw.decode("utf-8", "ignore")
                if len(result) == 16 or len(raw) > remaining:
                    return result, True
                result.append({"path": ".agents/skills/" + name + "/SKILL.md", "frontMatter": front_matter})
                remaining -= len(raw)
                break
        return result, unscanned
    finally:
        os.close(descriptor)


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


def main():
    request = sys.stdin.buffer.read(2049)
    if len(request) > 2048:
        raise ToolInputError("project instructions request is too large")
    options = json.loads(request)
    result = workspace_instructions(sys.argv[1], sys.argv[3], options["maxBytes"])
    if options.get("includeSkills") is True and sys.argv[3] == ".":
        result["skills"], result["skillsTruncated"] = project_skill_metadata(sys.argv[1])
    print(json.dumps(result, ensure_ascii=False))


if __name__ == "__main__":
    run_cli(main)
