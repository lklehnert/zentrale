package remote

import (
	_ "embed"
	"errors"
	"path"
)

//go:embed scripts/task_worktree.py
var taskWorktreeScript string

const taskWorktreeDirectory = ".zentrale-task-worktrees"

// TaskWorktreePath is relative to the project mount and shared by the shell,
// structured file tools, terminal and editor. It is not a security boundary.
func TaskWorktreePath(id string) string {
	return path.Join(taskWorktreeDirectory, id)
}

func taskWorktreeCommand(execution Execution, level string, builtIn bool) (string, error) {
	if level != SandboxMicroVM || !builtIn {
		return "", errors.New("task worktrees require the built-in project MicroVM")
	}
	if !ValidID(execution.TaskWorktreeID) {
		return "", errors.New("invalid task worktree identity")
	}

	checkout := execution.TaskCheckoutPath
	if checkout == "" {
		checkout = "."
	}
	return "python3 -I -c " + Quote(taskWorktreeScript) + " " + Quote(execution.TaskWorktreeID) + " " + Quote(checkout) + " || exit 1\n" +
		"CDPATH= cd -- " + Quote("./"+TaskWorktreePath(execution.TaskWorktreeID)) + " || exit 1\n" + execution.Command, nil
}
