"""Prepare a task checkout in the managed guest, never on the execution host."""

import fcntl
import os
import subprocess
import sys
from pathlib import Path


def git(directory, *args, capture=True):
    return subprocess.run(
        ["git", "-C", directory, "-c", "core.hooksPath=/dev/null", *args],
        stdout=subprocess.PIPE if capture else sys.stderr,
        text=True,
        check=True,
    ).stdout


def prepare(task, checkout):
    workspace = Path.cwd()
    root = workspace / ".zentrale-task-worktrees"
    repo = (workspace / checkout).resolve()
    if not repo.is_relative_to(workspace) or not (repo / ".git").exists():
        raise ValueError("A task worktree needs an existing project Git checkout")
    if root.is_symlink():
        raise ValueError("Task worktree directory must not be a symlink")
    root.mkdir(exist_ok=True)
    target = root / task
    lock_fd = os.open(root / ".lock", os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
    with os.fdopen(lock_fd, "r+") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        common = git(repo, "rev-parse", "--path-format=absolute", "--git-common-dir").strip()
        if target.is_symlink():
            raise ValueError("Task checkout must not be a symlink")
        if target.exists():
            if (
                not (target / ".git").is_file()
                or git(target, "rev-parse", "--show-toplevel").strip() != str(target)
                or git(target, "rev-parse", "--path-format=absolute", "--git-common-dir").strip() != common
            ):
                raise ValueError("Existing task checkout is not a worktree of the project repository")
            return

        if repo == workspace:
            # Keep task directories out of base-repo status without modifying tracked files.
            exclude = Path(common) / "info" / "exclude"
            rule = "/.zentrale-task-worktrees/"
            exclude.parent.mkdir(exist_ok=True)
            if not exclude.exists() or rule not in exclude.read_text().splitlines():
                with exclude.open("a") as rules:
                    rules.write("\n" + rule + "\n")

        branch = "zentrale/task-" + task
        git(repo, "worktree", "add", "--relative-paths", "-b", branch, str(target), "HEAD", capture=False)


try:
    prepare(*sys.argv[1:])
except (OSError, ValueError, subprocess.CalledProcessError) as error:
    sys.exit(f"Cannot prepare task worktree: {error}")
