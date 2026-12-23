// Package ramdir keeps private session data off durable filesystems.
package ramdir

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"

	"golang.org/x/sys/unix"
)

// Both Go heap pages and tmpfs files can otherwise be swapped to disk.
func CheckSwap() error {
	swaps, err := os.ReadFile("/proc/swaps")
	if err == nil && bytes.HasPrefix(swaps, []byte("Filename")) && !bytes.Contains(bytes.TrimSpace(swaps), []byte("\n")) {
		return nil
	}
	if limit, err := os.ReadFile("/sys/fs/cgroup/memory.swap.max"); err == nil && string(bytes.TrimSpace(limit)) == "0" {
		return nil
	}
	return errors.New("private chats require disabled swap")
}

func Check(root string) error {
	if err := CheckSwap(); err != nil {
		return err
	}
	var fs unix.Statfs_t
	if !filepath.IsAbs(root) || unix.Statfs(root, &fs) != nil || fs.Type != unix.TMPFS_MAGIC {
		return errors.New("private chats require tmpfs")
	}
	return nil
}

func New(root string) (string, error) {
	if err := Check(root); err != nil {
		return "", err
	}
	return os.MkdirTemp(root, "session-")
}
