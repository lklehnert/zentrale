package remote

import (
	"context"
	"errors"
)

// The caller holds the owner's VM lock. Pin both roots without following
// symlinks and copy only this chat, including its private /tmp backing. GNU cp
// preserves sparse files and links within the copy, never links to the source.
var shortChatCopyScript = projectScratchScript + `
import sys

workspace, source, destination = sys.argv[1:]
try:
    root = open_owned_directory(Path(workspace))
    if os.fstat(root).st_mode & 0o077:
        raise RuntimeError("short-chat workspace must be private")
    os.fchdir(root)
    chat = open_owned_directory(Path(source))
except FileNotFoundError:
    # The placement is shared by the owner's chats. This one may never have run.
    sys.exit(0)

reject_scratch_mounts(Path(workspace) / source)
os.mkdir(destination, 0o700)
os.set_inheritable(chat, True)
os.execvp("cp", ["cp", "-a", "--reflink=auto", "--one-file-system", "--",
                 f"/proc/self/fd/{chat}/.", destination])
`

// CopyShortChatDirectory operates on the pinned host without booting the guest.
// The destination ID is unpublished until the transcript transaction commits.
func CopyShortChatDirectory(ctx context.Context, connection *Connection, scope, source, destination string) error {
	if source == destination || !shortChatDirectoryPattern.MatchString(source) || !shortChatDirectoryPattern.MatchString(destination) {
		return errors.New("invalid short-chat directory")
	}
	workspace, err := ShortChatWorkspacePath(connection, scope)
	if err != nil {
		return err
	}
	return runShortChatStorage(ctx, connection, shortChatCopyScript, workspace, source, destination)
}
