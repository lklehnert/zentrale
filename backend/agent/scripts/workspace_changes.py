"""Read a bounded Git status or patch inside a project's guest."""

import json
import os
from pathlib import Path
import subprocess
import sys


def git(repo, args, limit):
    env = {
        "PATH": "/usr/bin:/bin",
        "LANG": "C.UTF-8",
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_TERMINAL_PROMPT": "0",
        "GIT_NO_LAZY_FETCH": "1",
    }
    command = [
        "git", "--no-pager", "--no-optional-locks", "--literal-pathspecs",
        "-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null", *args,
    ]
    with subprocess.Popen(command, cwd=repo, env=env, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as process:
        value = process.stdout.read(limit + 1)
        truncated = len(value) > limit
        if truncated:
            process.kill()
        return value[:limit], process.wait(), truncated


def patch(repo, filename, status):
    kind = "created" if status == "??" or "A" in status else (
        "deleted" if "D" in status else "modified"
    )
    file = repo / filename
    try:
        oversized = file.lstat().st_size > 8 * 1024 * 1024
    except FileNotFoundError:
        oversized = False
    if oversized:
        return {"kind": kind, "notice": "too_large"}
    diff = ["diff", "--no-ext-diff", "--no-textconv", "--no-color", "--no-renames"]
    _, head, _ = git(repo, ["rev-parse", "--verify", "HEAD"], 128)
    if status == "??" or head != 0:
        args = [*diff, "--no-index", "--", "/dev/null", filename]
        success = (0, 1)
    else:
        args = [*diff, "--ignore-submodules=dirty", "HEAD", "--", filename]
        success = (0,)
    data, exit_code, truncated = git(repo, args, 48 * 1024)
    lines = data.decode("utf-8", errors="replace")
    notice = ""
    if truncated:
        lines = lines.rpartition("\n")[0]
        notice = "preview_truncated"
    elif exit_code not in success:
        lines, notice = "", "unavailable"
    elif any(line.startswith("Binary files ") for line in lines.splitlines()):
        lines, notice = "", "binary"

    body = lines.partition("\n@@ ")[2].splitlines()
    return {
        "kind": kind, "patch": lines, "truncated": truncated, "notice": notice,
        "added": sum(line.startswith("+") for line in body),
        "removed": sum(line.startswith("-") for line in body),
    }


def changes(workspace, names, requested):
    if requested and (Path(requested).is_absolute() or ".." in Path(requested).parts):
        return {"files": [], "truncated": False, "diff": None}
    root = workspace.resolve()
    files, diff, truncated, found = [], None, False, False
    path_bytes = 0
    for name in dict.fromkeys(names):
        repo = (root / name).resolve()
        if not repo.is_relative_to(root) or not (repo / ".git").exists():
            continue
        found = True
        prefix = "" if name == "." else name + "/"
        args = ["status", "--porcelain=v1", "-z", "--untracked-files=all",
                "--no-renames", "--ignore-submodules=dirty"]
        if requested:
            if not requested.startswith(prefix) or requested == prefix:
                continue
            args += ["--", requested.removeprefix(prefix)]
        raw, code, cut = git(repo, args, 48 * 1024)
        if code != 0 and not cut:
            raise SystemExit("Unable to read Git status in the project workspace.")
        truncated |= cut
        for entry in raw.split(b"\0")[:-1]:
            status, filename = entry[:2].decode("ascii"), os.fsdecode(entry[3:])
            path = prefix + filename
            if name == "." and path.rstrip("/") in names:
                continue
            if requested:
                if path == requested:
                    diff = {"path": path, **patch(repo, filename, status)}
                    return {"files": [], "truncated": False, "diff": diff}
                continue
            path_bytes += len(entry)
            if len(files) == 200 or path_bytes > 48 * 1024:
                return {"files": files, "truncated": True, "diff": None}
            files.append({"path": path, "status": status})
    if not found:
        raise SystemExit("No Git working tree is available in this project.")
    return {"files": files, "truncated": truncated, "diff": diff}


if __name__ == "__main__":
    root, names, filename = sys.argv[1:]
    workspace = Path.cwd()
    selected = (workspace / root).resolve()
    if not selected.is_relative_to(workspace):
        raise SystemExit("Invalid project worktree.")
    print(json.dumps(changes(selected, json.loads(names), filename)))
