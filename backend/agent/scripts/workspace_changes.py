"""Inspect and update the selected Git working tree inside the project VM."""

import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import time


DIFF = ["diff", "--no-ext-diff", "--no-textconv", "--no-color", "--no-renames"]


def git(repo, args, limit, write=False):
    env = {
        "PATH": "/usr/local/bin:/usr/bin:/bin",
        "HOME": os.environ.get("HOME", "/home/zentrale"),
        "LANG": "C.UTF-8",
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_TERMINAL_PROMPT": "0",
        "GIT_NO_LAZY_FETCH": "1",
    }
    if write:
        for name in ("GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_COMMITTER_NAME", "GIT_COMMITTER_EMAIL"):
            if name in os.environ:
                env[name] = os.environ[name]
    command = [
        "git", "--no-pager", "--no-optional-locks", "--literal-pathspecs",
        "-c", "core.fsmonitor=false", *args,
    ]
    with subprocess.Popen(command, cwd=repo, env=env, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT if write else subprocess.DEVNULL) as process:
        value = process.stdout.read(limit + 1)
        truncated = len(value) > limit
        if truncated:
            if write:
                while process.stdout.read(8192):
                    pass
            else:
                process.kill()
        return value[:limit], process.wait(), truncated


def line_counts(added, removed):
    if added == b"-" and removed == b"-":
        return {"added": 0, "removed": 0, "binary": True}
    return {"added": int(added), "removed": int(removed)}


def new_file_args(repo, filename):
    file = repo / filename
    if not file.parent.resolve().is_relative_to(repo):
        return None
    try:
        mode = file.lstat().st_mode
    except FileNotFoundError:
        return None
    if stat.S_ISREG(mode) or stat.S_ISLNK(mode):
        # A literal filename of "-" must not read Git's standard input.
        return ["--no-index", "--", "/dev/null", "./" + filename]
    return None


def diff_stats(repo, files, head):
    tracked = [filename for state, filename in files if head and state != "??"]
    stats = {}
    if tracked:
        data, code, truncated = git(repo, [
            *DIFF, "--numstat", "-z", "--ignore-submodules=dirty", head, "--", *tracked,
        ], 64 * 1024)
        if code == 0 and not truncated:
            stats = dict.fromkeys(tracked, line_counts(b"0", b"0"))
            for entry in data.split(b"\0")[:-1]:
                added, removed, filename = entry.split(b"\t", 2)
                stats[os.fsdecode(filename)] = line_counts(added, removed)
    for state, filename in files:
        if head and state != "??":
            continue
        args = new_file_args(repo, filename)
        if args is None:
            continue
        data, code, truncated = git(repo, [*DIFF, "--numstat", "-z", *args], 16 * 1024)
        if code in (0, 1) and not truncated:
            if not data:
                stats[filename] = line_counts(b"0", b"0")
            else:
                added, removed, _ = data.split(b"\t", 2)
                stats[filename] = line_counts(added, removed)
    return stats


def patch(repo, filename, status, head, stats=None):
    kind = "created" if status == "??" or "A" in status else (
        "deleted" if "D" in status else "modified"
    )
    file = repo / filename
    counts = {key: stats[key] for key in ("added", "removed")} if stats else {}
    if not file.parent.resolve().is_relative_to(repo):
        return {"kind": kind, "notice": "unavailable", **counts}
    if stats and stats.get("binary"):
        return {"kind": kind, "notice": "binary", **counts}
    try:
        oversized = file.lstat().st_size > 8 * 1024 * 1024
    except FileNotFoundError:
        oversized = False
    if oversized:
        return {"kind": kind, "notice": "too_large", **counts}
    if status == "??" or not head:
        args = new_file_args(repo, filename)
        if args is None:
            return {"kind": kind, "notice": "unavailable", **counts}
        success = (0, 1)
    else:
        args = ["--ignore-submodules=dirty", head, "--", filename]
        success = (0,)
    data, exit_code, truncated = git(repo, [*DIFF, *args], 48 * 1024)
    lines = data.decode("utf-8", errors="replace")
    notice = ""
    if truncated:
        lines = lines.rpartition("\n")[0]
        notice = "worktree_truncated"
    elif exit_code not in success:
        lines, notice = "", "unavailable"
    elif any(line.startswith("Binary files ") for line in lines.splitlines()):
        lines, notice = "", "binary"

    if not counts:
        body = lines.partition("\n@@ ")[2].split("\n")
        counts = {
            "added": sum(line.startswith("+") for line in body),
            "removed": sum(line.startswith("-") for line in body),
        }
    if not lines and not notice:
        kind = "unchanged"
    return {
        "kind": kind, "patch": lines, "truncated": truncated, "notice": notice,
        **counts,
    }


def read_git(repo, *args):
    data, code, truncated = git(repo, args, 4096)
    return data.decode("utf-8", errors="replace").strip() if code == 0 and not truncated else ""


def repo_state(repo, name, read_only, files):
    branch = read_git(repo, "symbolic-ref", "--quiet", "--short", "HEAD")
    head = read_git(repo, "rev-parse", "--verify", "HEAD")
    upstream = read_git(repo, "config", "--get", f"branch.{branch}.remote") if branch else ""
    remote = (read_git(repo, "config", "--get", f"branch.{branch}.pushRemote")
              or read_git(repo, "config", "--get", "remote.pushDefault")
              or upstream or "origin")
    ref = read_git(repo, "config", "--get", f"branch.{branch}.merge") if remote == upstream else ""
    ref = ref or f"refs/heads/{branch}"
    urls = read_git(repo, "remote", "get-url", "--push", "--all", "--", remote).splitlines()
    push_target = ""
    if (branch and len(urls) == 1 and urls[0] != "DISABLED_READ_ONLY"
            and ref.startswith("refs/heads/") and not read_only):
        _, code, _ = git(repo, ["check-ref-format", ref], 128)
        if code == 0:
            push_target = remote + "/" + ref.removeprefix("refs/heads/")
    revision = hashlib.sha256(json.dumps([head, branch, remote, ref, urls, files]).encode()).hexdigest()
    return {
        "path": name, "branch": branch, "revision": revision, "pushTarget": push_target,
        "canPush": bool(push_target and head),
    }, head, remote, ref


def status(repo, filename=""):
    args = ["status", "--porcelain=v1", "-z", "--untracked-files=all",
            "--no-renames", "--ignore-submodules=dirty"]
    if filename:
        args += ["--", filename]
    raw, code, truncated = git(repo, args, 48 * 1024)
    if code != 0 and not truncated:
        raise ValueError("Unable to read Git status in the project workspace.")
    entries = [(entry[:2].decode("ascii"), os.fsdecode(entry[3:]))
               for entry in raw.split(b"\0")[:-1]]
    return entries, truncated


def run_write(repo, *args):
    data, code, _ = git(repo, args, 4096, write=True)
    if code:
        output = data.decode("utf-8", errors="replace").strip()
        output = re.sub(r"(https?://)[^/\s@]+@", r"\1[redacted]@", output)
        raise ValueError(output or f"git {args[0]} failed")


def initial_diffs(files, repositories, heads, selected):
    if not files:
        return []
    primary = next((file for file in files if file["path"] == selected), files[0])
    ordered = sorted(files, key=lambda file: (
        file["repository"] != primary["repository"],
        file["path"] != primary["path"],
        file["path"],
    ))
    # Reuse the status scan and VM invocation, with a small budget for
    # neighbouring patches so a large worktree cannot delay the initial view.
    deadline = time.monotonic() + 0.15
    remaining = 160 * 1024
    diffs = []
    for file in ordered[:8]:
        name, path = file["repository"], file["path"]
        filename = path if name == "." else path.removeprefix(name + "/")
        diff = {"path": path, **patch(
            repositories[name], filename, file["status"], heads[name], file.get("stats")
        )}
        remaining -= len(json.dumps(diff, ensure_ascii=True))
        if remaining < 0 and diffs:
            break
        diffs.append(diff)
        if remaining <= 0 or time.monotonic() >= deadline:
            break
    return diffs


def changes(workspace, names, request):
    root = workspace.resolve(strict=True)
    if names is None:
        # The guest mounts only this conversation. Never follow a link to
        # discover another checkout or use discovery as write authorization.
        if request.get("action"):
            raise ValueError("This workspace is read-only.")
        names = {".": True}
        with os.scandir(root) as entries:
            for index, entry in enumerate(entries):
                if index >= 4096 or len(names) > 32:
                    raise ValueError("Too many entries to inspect the workspace.")
                if (entry.name != ".zentrale-tmp" and entry.is_dir(follow_symlinks=False)
                        and (Path(entry.path) / ".git").exists()):
                    names[entry.name] = True
    repositories = {}
    for name in names:
        repo = (root / name).resolve()
        if (repo.is_relative_to(root) and (repo / ".git").exists()
                and read_git(repo, "rev-parse", "--show-toplevel") == str(repo)):
            repositories[name] = repo
    if not repositories:
        raise ValueError("No Git working tree is available in this workspace.")

    result = {"files": [], "repositories": [], "truncated": False, "diff": None}
    requested = request.get("path", "")
    action = request.get("action", "")
    if action:
        name = request["repository"]
        repo = repositories.get(name)
        if repo is None:
            raise ValueError("The selected repository is unavailable.")
        files, truncated = status(repo)
        state, head, remote, ref = repo_state(repo, name, names[name], files)
        if not state["branch"] or state["revision"] != request["revision"]:
            raise ValueError("The branch or push target changed. Reload the Git changes.")
        if action == "commit":
            # Do not silently include nested repositories or files omitted from the list.
            prefix = "" if name == "." else name + "/"
            paths = [file for _, file in files if (prefix + file).rstrip("/") not in repositories]
            if truncated or len(paths) > 200:
                raise ValueError("Too many changes for a commit from this dialog.")
            if not paths:
                raise ValueError("There are no changes to commit.")
            run_write(repo, "add", "--all", "--", *paths)
            run_write(repo, "commit", "--only", "-m", request["message"], "--", *paths)
        elif action == "push":
            if not state["canPush"]:
                raise ValueError("The branch has no writable push target.")
            run_write(repo, "-c", "push.followTags=false", "-c", "protocol.ext.allow=never",
                      "push", "--porcelain", "--", remote, f"{head}:{ref}")
        else:
            raise ValueError("Unknown Git action.")

    path_bytes = 0
    heads = {}
    for name, repo in repositories.items():
        prefix = "" if name == "." else name + "/"
        if requested and (not requested.startswith(prefix) or requested == prefix):
            continue
        filename = requested.removeprefix(prefix) if requested else ""
        files, cut = status(repo, filename)
        if not requested:
            state, heads[name], _, _ = repo_state(repo, name, names[name], files)
            result["repositories"].append(state)
        result["truncated"] |= cut
        visible = []
        for state, file in files:
            path = prefix + file
            if path.rstrip("/") in repositories:
                continue
            if requested:
                if path == requested:
                    head = read_git(repo, "rev-parse", "--verify", "HEAD")
                    stats = diff_stats(repo, [(state, file)], head)
                    result["diff"] = {"path": path, **patch(repo, file, state, head, stats.get(file))}
                    return result
                continue
            path_bytes += len(os.fsencode(path))
            if len(result["files"]) == 200 or path_bytes > 48 * 1024:
                result["truncated"] = True
                break
            entry = {"path": path, "status": state, "repository": name}
            result["files"].append(entry)
            visible.append((file, entry))
        if visible:
            stats = diff_stats(repo, [(entry["status"], file) for file, entry in visible], heads[name])
            for file, entry in visible:
                if file in stats:
                    entry["stats"] = stats[file]
    if not requested:
        result["diffs"] = initial_diffs(result["files"], repositories, heads, request.get("selected"))
    return result


if __name__ == "__main__":
    root, names, request = sys.argv[1:]
    workspace = Path.cwd()
    selected = (workspace / root).resolve()
    try:
        if not selected.is_relative_to(workspace):
            raise ValueError("Invalid project worktree.")
        result = changes(selected, json.loads(names), json.loads(request))
    except (OSError, ValueError) as error:
        result = {"error": str(error)}
    print(json.dumps(result, ensure_ascii=True))
