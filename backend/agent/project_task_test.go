package agent

import (
	"testing"
)

func TestTaskFilePath(t *testing.T) {
	const worktree = ".zentrale-task-worktrees/task"
	const guest = "/home/zentrale/project/"
	for _, tc := range []struct {
		path string
		want string
	}{
		{"README.md", "README.md"},
		{guest + worktree, "."},
		{guest + worktree + "/src/main.go", "./src/main.go"},
		{"/tmp/zentrale/test.log", "/tmp/zentrale/test.log"},
	} {
		if got, err := taskFilePath(tc.path, worktree); got != tc.want || err != nil {
			t.Errorf("taskFilePath(%q) = %q, %v; want %q", tc.path, got, err, tc.want)
		}
	}
	for _, invalid := range []string{guest + "README.md", guest + worktree + "/../other/README.md"} {
		if _, err := taskFilePath(invalid, worktree); err == nil {
			t.Errorf("accepted guest path outside the task checkout: %q", invalid)
		}
	}
}
