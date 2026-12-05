"""Capture bounded project observations using fixed read-only operations."""

import json
import os
import selectors
import shutil
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager

from zentrale_files import ToolInputError, read_file, run_cli
from zentrale_workspace_instructions import workspace_instructions

MAX_INPUT = 16 * 1024
MAX_OUTPUT = 8000
ITEM_TIMEOUT = 8
SYSTEM_PATH = "/usr/bin:/bin:/usr/sbin:/sbin"


@contextmanager
def workspace_path(root, filename, directory):
    parts = filename.split("/")
    if filename.startswith("/") or ".." in parts:
        raise ToolInputError("path leaves the workspace")
    parts = [part for part in parts if part and part != "."]

    flags = os.O_PATH | os.O_DIRECTORY | os.O_NOFOLLOW
    descriptor = os.open(root, flags)
    try:
        for index, part in enumerate(parts):
            final_file = index == len(parts) - 1 and not directory
            mode = (os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW) if final_file else flags
            child = os.open(part, mode, dir_fd=descriptor)
            os.close(descriptor)
            descriptor = child
        yield "/proc/self/fd/" + str(descriptor)
    finally:
        os.close(descriptor)


def bounded_output(command, cwd, budget, limit):
    deadline = time.monotonic() + ITEM_TIMEOUT
    with subprocess.Popen(
        command, cwd=cwd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, env={"PATH": SYSTEM_PATH, "LANG": "C.UTF-8"},
    ) as process, selectors.DefaultSelector() as selector:
        selector.register(process.stdout, selectors.EVENT_READ)
        output = bytearray()
        line_count = 0
        try:
            while len(output) <= budget and line_count <= limit:
                if not selector.select(max(0, deadline - time.monotonic())):
                    raise ToolInputError("search timed out; use a narrower path or glob")
                chunk = os.read(process.stdout.fileno(), budget + 1 - len(output))
                if not chunk:
                    break
                output.extend(chunk)
                line_count += chunk.count(b"\n")
            truncated = len(output) > budget or line_count > limit
            if not truncated:
                code = process.wait(timeout=max(0, deadline - time.monotonic()))
                if code not in (0, 1):
                    raise ToolInputError(output[:240].decode("utf-8", "replace").strip()
                                         or "ripgrep failed")
        except subprocess.TimeoutExpired as failure:
            raise ToolInputError("search timed out; use a narrower path or glob") from failure
        finally:
            if process.returncode is None:
                process.kill()
        lines = bytes(output[:budget]).splitlines(keepends=True)
        return b"".join(lines[:limit]), truncated or len(lines) > limit


def inspect_item(root, item, budget):
    action, filename = item["action"], item["path"]
    result = {"action": action, "path": filename}
    try:
        if action == "instructions":
            result.update(workspace_instructions(root, filename, budget))
            return result
        if action not in ("read", "search", "files"):
            raise ToolInputError("unknown workspace inspection")
        with workspace_path(root, filename, directory=action != "read") as target:
            if action == "read":
                read = read_file(target, {"offset": item.get("offset", 1), "limit": item.get("limit", 60)})
                content = read["content"].encode("utf-8")
                result.update(offset=read["offset"], totalLines=read["totalLines"], hasMore=read["hasMore"])
                truncated = len(content) > budget
            else:
                rg = shutil.which("rg", path=SYSTEM_PATH)
                if rg is None:
                    raise ToolInputError("ripgrep is unavailable in this sandbox")
                command = [rg, "--no-config", "--color=never", "--threads=1", "--line-buffered"]
                if item.get("glob"):
                    command.append("--glob=" + item["glob"])
                if action == "files":
                    command.append("--files")
                else:
                    command.extend(["--no-heading", "--line-number", "--with-filename",
                                    "--max-columns=320", "--max-filesize=2M", "-e", item["pattern"]])
                content, truncated = bounded_output(command + ["--", "."], target, budget, item.get("limit", 60))
        result.update(content=content[:budget].decode("utf-8", "ignore"), truncated=truncated)
    except (OSError, ToolInputError) as failure:
        if isinstance(failure, OSError):
            failure = failure.strerror or "workspace path is unavailable"
        result["error"] = str(failure)[:240]
    return result


def inspect_workspace(root, items):
    if not isinstance(items, list) or not 1 <= len(items) <= 8:
        raise ToolInputError("inspect_workspace requires 1–8 items")
    budget = min(4000, MAX_OUTPUT // len(items))
    with ThreadPoolExecutor(max_workers=2) as workers:
        return {"items": list(workers.map(lambda item: inspect_item(root, item, budget), items))}


def main():
    payload = sys.stdin.buffer.read(MAX_INPUT + 1)
    if len(payload) > MAX_INPUT:
        raise ToolInputError("workspace inspection request exceeds 16 KiB")
    print(json.dumps(inspect_workspace(sys.argv[1], json.loads(payload)), ensure_ascii=False))


if __name__ == "__main__":
    run_cli(main)
