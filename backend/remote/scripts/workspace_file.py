"""Stream a regular project file or an image inside an isolated guest."""

import errno
import os
import stat
import sys


def open_workspace_file(root, relative, scratch):
    components = relative.split("/")
    if any(part in ("", ".", "..") for part in components):
        raise FileNotFoundError(errno.ENOENT, "invalid workspace path")

    directory = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    if scratch:
        try:
            parent = open_owned_directory(resolve_project_scratch(Path(root)))
        except RuntimeError as error:
            raise FileNotFoundError(errno.ENOENT, "invalid project scratch") from error
    else:
        parent = os.open(root, directory)
    try:
        for component in components[:-1]:
            child = os.open(component, directory, dir_fd=parent)
            os.close(parent)
            parent = child
        flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
        return os.open(components[-1], flags, dir_fd=parent)
    finally:
        os.close(parent)


def open_guest_file(filename):
    # Pin the resolved inode before opening it for reading, including symlinks.
    # This avoids opening devices or waiting on FIFOs anywhere in the guest.
    descriptor = os.open(filename, os.O_PATH)
    try:
        if not stat.S_ISREG(os.fstat(descriptor).st_mode):
            raise FileNotFoundError(errno.ENOENT, "not a regular file")
        return os.open("/proc/self/fd/" + str(descriptor), os.O_RDONLY)
    finally:
        os.close(descriptor)


def send_file(root, filename, limit, scratch):
    try:
        descriptor = (
            open_workspace_file(root, filename, scratch) if root else open_guest_file(filename)
        )
    except OSError as error:
        if error.errno not in (
            errno.ENOENT, errno.ENOTDIR, errno.ELOOP, errno.EACCES, errno.ENAMETOOLONG,
        ):
            raise
        print("missing", flush=True)
        return

    try:
        metadata = os.fstat(descriptor)
        if not stat.S_ISREG(metadata.st_mode):
            print("missing", flush=True)
            return
        if metadata.st_size > limit:
            print("too_large", flush=True)
            return

        remaining = metadata.st_size
        print(remaining, flush=True)
        with os.fdopen(descriptor, "rb", closefd=False) as source:
            while remaining:
                data = source.read(min(remaining, 65536))
                if not data:
                    break
                sys.stdout.buffer.write(data)
                remaining -= len(data)
    finally:
        os.close(descriptor)


send_file(sys.argv[1], sys.argv[2], int(sys.argv[3]), "scratch" in sys.argv[4:])
