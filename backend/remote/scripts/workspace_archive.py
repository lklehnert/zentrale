"""Read-only Git preflight, executed inside an isolated project sandbox."""

import json
import os
import subprocess
import sys
from pathlib import Path


def git(directory, *arguments):
    environment = {
        "PATH": "/usr/bin:/bin",
        "HOME": "/nonexistent",
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_OPTIONAL_LOCKS": "0",
        "GIT_TERMINAL_PROMPT": "0",
        "LC_ALL": "C",
    }
    return subprocess.run(
        ["git", "-C", directory, "-c", "core.fsmonitor=false", *arguments],
        env=environment,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        check=True,
        timeout=30,
    ).stdout


def unreadable(error):
    raise error


def git_url(url):
    return url.rstrip("/").removesuffix(".git")


def pinned_lake_package(directory, checked):
    if directory.parent.parts[-2:] != (".lake", "packages"):
        return False
    lake = directory.parents[2]
    if not any(parent in checked for parent in directory.parents[2:]):
        return False
    metadata = directory / ".git"
    if not metadata.is_dir() or metadata.is_symlink():
        return False

    try:
        git(lake, "check-ignore", "--quiet", "--", f".lake/packages/{directory.name}")
        manifest = json.loads(git(lake, "show", "HEAD:./lake-manifest.json"))
        if not isinstance(manifest, dict) or manifest.get("packagesDir") != ".lake/packages":
            return False
        packages = manifest.get("packages")
        if not isinstance(packages, list):
            return False
        matches = [p for p in packages if isinstance(p, dict) and p.get("name") == directory.name]
        if len(matches) != 1:
            return False
        package = matches[0]
        url = package.get("url")
        if package.get("type") != "git" or not isinstance(url, str) or not url.startswith("https://"):
            return False
        origin = git(directory, "config", "--get", "remote.origin.url").decode().strip()
        head = git(directory, "rev-parse", "--verify", "HEAD").decode().strip()
        return package.get("rev") == head and git_url(origin) == git_url(url)
    except (subprocess.CalledProcessError, ValueError):
        return False


def unpublished(directory, checked):
    if not git(directory, "rev-list", "--max-count=1", "HEAD", "--branches", "--tags", "--not", "--remotes"):
        return False
    if not pinned_lake_package(directory, checked):
        return True

    # The committed manifest accounts for this exact HEAD and its history.
    if git(directory, "rev-list", "--max-count=1", "--branches", "--not", "--remotes", "HEAD"):
        return True

    # Clones import upstream tags even when no upstream branch reaches them.
    # Protect any tag-only commit that also appears in local history, e.g.
    # after deleting a draft branch. Comparing counts keeps the walk in Git
    # and avoids blocking on unrelated, discarded reflog entries.
    tags = ("rev-list", "--count", "--tags", "--not", "--remotes", "HEAD")
    count = git(directory, *tags)
    if count.strip() == b"0":
        return False
    if not git(directory, "reflog", "show", "-1", "--format=%H", "HEAD"):
        return True
    return count != git(directory, *tags, "--reflog")


def main():
    checked = set()
    for directory, children, files in os.walk(".", onerror=unreadable):
        if "HEAD" in files and {"objects", "refs"}.issubset(children):
            raise ValueError("Remove or export bare Git repositories before archiving")

        if ".git" not in children and ".git" not in files:
            continue

        if ".git" in children:
            children.remove(".git")

        directory = Path(directory)
        if git(directory, "status", "--porcelain=v1", "--untracked-files=all", "--ignore-submodules=none"):
            raise ValueError(f"Commit or discard local changes in {directory} before archiving")

        if git(directory, "for-each-ref", "--count=1", "refs/stash"):
            raise ValueError(f"Save or discard stashed changes in {directory} before archiving")

        if unpublished(directory, checked):
            raise ValueError(f"Push local commits in {directory} before archiving")
        checked.add(directory)


try:
    main()
except ValueError as error:
    sys.exit(str(error))
except (OSError, subprocess.SubprocessError):
    sys.exit("Cannot verify that all project Git worktrees are clean")
