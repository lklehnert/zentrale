import fcntl
import json
import os
import pwd
import re
import secrets
import stat
import sys


def key_entries(lines, key):
    # OpenSSH's optional first field may contain quoted spaces. Keep these
    # options verbatim, as well as comments and every unrelated authorization.
    token = rb'(?:[^ \t"\r\n]|"(?:\\.|[^"\\\r\n])*")+'
    key_type, key_blob = map(re.escape, key.split())
    pattern = re.compile(
        rb'^[ \t]*(?:(?P<options>' + token + rb')[ \t]+)?(?P<key>'
        + key_type + rb'[ \t]+' + key_blob + rb')(?=[ \t\r\n]|$)'
    )
    for index, line in enumerate(lines):
        if line.lstrip().startswith(b'#'):
            continue
        match = pattern.match(line)
        if match is None:
            continue
        if b'cert-authority' in (match['options'] or b'').lower():
            raise ValueError('legacy SSH key is a certificate authority')
        yield index, match.span('key')


def rotated_lines(data, action, old_key, new_key):
    # sshd reads LF-delimited lines. An embedded CR cannot start a second key.
    lines = data.split(b'\n')
    replacements = {
        index: lines[index][:start] + new_key + lines[index][end:]
        for index, (start, end) in key_entries(lines, old_key)
    }
    candidate_entries = {index: lines[index] for index, _ in key_entries(lines, new_key)}
    if action == 'stage':
        if not replacements:
            raise ValueError('legacy SSH key is absent from authorized_keys')
        result = []
        for index, line in enumerate(lines):
            if index not in candidate_entries:
                result.append(line)
            if index in replacements:
                result.append(replacements[index])
        return b'\n'.join(result)
    if action != 'retire':
        raise ValueError('invalid SSH key rotation action')
    if replacements and list(replacements.values()) != list(candidate_entries.values()):
        raise ValueError('replacement authorization differs from the legacy entry')
    return b'\n'.join(line for index, line in enumerate(lines) if index not in replacements)


def update(directory, action, old_key, new_key):
    flags = os.O_NOFOLLOW | os.O_NONBLOCK
    with os.fdopen(os.open('authorized_keys', os.O_RDONLY | flags, dir_fd=directory), 'rb') as current:
        fcntl.flock(current, fcntl.LOCK_EX)
        original = os.fstat(current.fileno())
        if (not stat.S_ISREG(original.st_mode) or original.st_nlink != 1
                or original.st_uid != os.geteuid() or original.st_mode & 0o022):
            raise ValueError('authorized_keys is not a regular, user-owned file')
        data = current.read(1024 * 1024 + 1)
        if len(data) > 1024 * 1024:
            raise ValueError('authorized_keys exceeds the rotation size limit')
        result = rotated_lines(data, action, old_key, new_key)
        if data == result:
            return
        if len(result) > 1024 * 1024:
            raise ValueError('replacement would exceed the rotation size limit')

        temporary = '.authorized_keys.zentrale-' + secrets.token_hex(12)
        fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=directory)
        try:
            with os.fdopen(fd, 'wb') as replacement:
                if original.st_gid != os.fstat(fd).st_gid:
                    os.fchown(fd, -1, original.st_gid)
                os.fchmod(fd, stat.S_IMODE(original.st_mode))
                if hasattr(os, 'listxattr'):
                    inherited = set(os.listxattr(fd))
                    for name in os.listxattr(current.fileno()):
                        value = os.getxattr(current.fileno(), name)
                        if name not in inherited or value != os.getxattr(fd, name):
                            os.setxattr(fd, name, value)
                replacement.write(result)
                replacement.flush()
                os.fsync(fd)
            latest = os.stat('authorized_keys', dir_fd=directory, follow_symlinks=False)
            if (latest.st_dev, latest.st_ino, latest.st_ctime_ns) != (
                    original.st_dev, original.st_ino, original.st_ctime_ns):
                raise ValueError('authorized_keys changed during rotation')
            os.replace(temporary, 'authorized_keys', src_dir_fd=directory, dst_dir_fd=directory)
            os.fsync(directory)
        finally:
            try:
                os.unlink(temporary, dir_fd=directory)
            except FileNotFoundError:
                pass


if __name__ == '__main__':
    try:
        action, old_key, new_key = json.load(sys.stdin)
        home = pwd.getpwuid(os.geteuid()).pw_dir
        directory = os.open(os.path.join(home, '.ssh'), os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            folder = os.fstat(directory)
            if folder.st_uid != os.geteuid() or folder.st_mode & 0o022:
                raise ValueError('.ssh is not a user-owned private directory')
            update(directory, action, old_key.strip().encode('ascii'), new_key.strip().encode('ascii'))
        finally:
            os.close(directory)
        print('zentrale: authorized_keys updated')
    except (OSError, ValueError) as error:
        sys.exit(f'SSH key rotation: {error}')
