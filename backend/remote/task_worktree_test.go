package remote

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

func TestTaskWorktreeKeepsTaskChangesSeparateAndBlocksArchive(t *testing.T) {
	parent := t.TempDir()
	root := filepath.Join(parent, "workspace")
	if err := os.Mkdir(root, 0700); err != nil {
		t.Fatal(err)
	}
	run := func(dir, program string, args ...string) string {
		t.Helper()
		command := exec.CommandContext(t.Context(), program, args...)
		command.Dir = dir
		output, err := command.CombinedOutput()
		if err != nil {
			t.Fatalf("%s in %s: %s (%v)", program, dir, output, err)
		}
		return strings.TrimSpace(string(output))
	}
	run(root, "git", "init", "--initial-branch=main")
	run(root, "git", "-c", "user.name=Test", "-c", "user.email=test@example.org", "commit", "--allow-empty", "-m", "Initial")
	run(root, "git", "update-ref", "refs/remotes/origin/main", "HEAD")

	// Probe the actual feature: Git help can abbreviate the option as --[no-]relative-paths.
	probe := filepath.Join(parent, "probe")
	cmd := exec.CommandContext(t.Context(), "git", "-C", root, "worktree", "add", "--relative-paths", "--detach", probe, "HEAD")
	if output, err := cmd.CombinedOutput(); err != nil {
		if strings.Contains(string(output), "unknown option") && strings.Contains(string(output), "relative-paths") {
			t.Skipf("Git does not support relative worktree paths: %s", run(root, "git", "--version"))
		}
		t.Fatalf("cannot create a relative worktree: %s (%v)", output, err)
	}
	run(root, "git", "worktree", "remove", probe)

	execution := Execution{TaskWorktreeID: "test-task", Command: "git branch --show-current"}
	if _, err := taskWorktreeCommand(execution, SandboxDisabled, false); err == nil {
		t.Fatal("allowed a task checkout outside a built-in project MicroVM")
	}
	if _, err := taskWorktreeCommand(execution, SandboxMicroVM, false); err == nil {
		t.Fatal("allowed a task checkout on a custom execution target")
	}
	command, err := taskWorktreeCommand(execution, SandboxMicroVM, true)
	if err != nil {
		t.Fatal(err)
	}

	for range 2 {
		if got := run(root, "sh", "-c", command); !strings.HasSuffix(got, "zentrale/task-test-task") {
			t.Fatalf("task command ran on the wrong branch: %q", got)
		}
	}
	// A VM can be restarted with the project mounted at a different path.
	moved := filepath.Join(parent, "remounted")
	if err := os.Rename(root, moved); err != nil {
		t.Fatal(err)
	}
	root = moved
	if got := run(root, "sh", "-c", command); got != "zentrale/task-test-task" {
		t.Fatalf("task branch was not available after remount: %q", got)
	}
	run(root, "sh", "-c", ArchiveGitCommand())
	draft := filepath.Join(root, TaskWorktreePath(execution.TaskWorktreeID), "draft.txt")
	if err := os.WriteFile(draft, []byte("unfinished work"), 0600); err != nil {
		t.Fatal(err)
	}
	if got := run(root, "git", "status", "--porcelain"); got != "" {
		t.Fatalf("task changes leaked into base checkout status: %q", got)
	}
	archive := exec.CommandContext(t.Context(), "sh", "-c", ArchiveGitCommand())
	archive.Dir = root
	if output, err := archive.CombinedOutput(); err == nil || !strings.Contains(string(output), "Commit or discard local changes") {
		t.Fatalf("archive check missed the task draft: %s (%v)", output, err)
	}
}
