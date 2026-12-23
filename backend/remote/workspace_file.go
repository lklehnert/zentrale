package remote

import (
	_ "embed"
	"strconv"
	"strings"
)

//go:embed scripts/workspace_file.py
var workspaceFileScript string

// WorkspaceFileCommand reads one regular file under a descriptor-relative root.
// An empty root selects the guest filesystem and is safe only in a VM command.
func WorkspaceFileCommand(root, filename string, limit int64) string {
	return workspaceFileCommand(workspaceFileScript, root, filename, limit)
}

func (connection *Connection) ProjectScratchFileCommand(projectID, filename string, limit int64) string {
	// Resolve only the alias managed by the MicroVM's scratch offload code.
	return workspaceFileCommand(projectScratchScript+"\n"+workspaceFileScript,
		connection.ProjectTemporaryDirectory(projectID), filename, limit, "scratch")
}

func workspaceFileCommand(script, root, filename string, limit int64, extra ...string) string {
	args := []string{root, strings.TrimPrefix(filename, "./"), strconv.FormatInt(limit, 10)}
	return ExecPythonCommand(script, append(args, extra...)...)
}
