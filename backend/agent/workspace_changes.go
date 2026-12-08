package agent

import (
	"context"
	"crypto/sha256"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

//go:embed scripts/workspace_changes.py
var workspaceChangesScript string

type WorkspaceChangedFile struct {
	Path   string `json:"path"`
	Status string `json:"status"`
}

type WorkspaceChanges struct {
	Files     []WorkspaceChangedFile `json:"files"`
	Truncated bool                   `json:"truncated"`
	Diff      *domain.FileChange     `json:"diff"`
}

// Read the actual worktree on its bound machine, without preparing sources or
// creating a task worktree. Git runs inside the existing project VM boundary.
func (engine *Engine) WorkspaceChanges(ctx context.Context, agentID, filename string) (WorkspaceChanges, error) {
	var result WorkspaceChanges
	var record domain.Agent
	if err := engine.Store.Load("agent", agentID, &record); err != nil ||
		record.ProjectID == "" || record.Role == "approver" {
		return result, errors.New("project workspace is unavailable")
	}
	if err := engine.projectEnvironmentAvailable(record.ProjectID); err != nil {
		return result, err
	}
	var project domain.Project
	if err := engine.Store.Load("project", record.ProjectID, &project); err != nil {
		return result, err
	}
	machineID, directory, err := engine.workspaceLocation(record, project)
	if err != nil || directory == "" {
		return result, errors.New("project workspace has not been prepared")
	}
	machine, err := engine.Remote.Connector.Machine(machineID)
	if err != nil {
		return result, err
	}
	if !remote.BuiltInMicroVMTarget(machine) {
		return result, errors.New("reading the working tree requires a managed project VM")
	}

	root, repositories := ".", []string{"."}
	if record.TaskWorktreeID != "" {
		if !remote.ValidID(record.TaskWorktreeID) {
			return result, errors.New("invalid worktree identity")
		}
		root = remote.TaskWorktreePath(record.TaskWorktreeID)
	} else {
		sources, err := engine.listAll("source", &project.ID, "name", "projectRoot")
		if err != nil {
			return result, err
		}
		for _, source := range sources {
			if name := stringArg(source, "name"); name != "" && !boolArg(source, "projectRoot") {
				repositories = append(repositories, name)
			}
		}
	}
	if len(filename) > 4096 || strings.ContainsRune(filename, 0) {
		return result, errors.New("invalid change path")
	}

	ctx, cancel := context.WithTimeout(ctx, fileOperationTimeout)
	defer cancel()
	release := engine.useEnvironment(agentID)
	defer release()
	connection, err := engine.Remote.Connector.Dial(ctx, machineID)
	if err != nil {
		return result, fmt.Errorf("connect to the project workspace: %w", err)
	}
	defer connection.Close()

	machine.StorageMounts, err = engine.Remote.PrepareStorage(ctx, connection, machine, project)
	if err != nil {
		return result, err
	}
	command, _, err := engine.sandboxWithRecovery(ctx, connection, machine, remote.Execution{
		AgentID: agentID, ProjectID: project.ID, Workspace: directory, Tooling: true,
		VMCommand: "exec python3 -I -c " + remote.Quote(workspaceChangesScript) + " " +
			remote.Quote(root) + " " + remote.Quote(JSON(repositories)) + " " + remote.Quote(filename),
	}, false)
	if err != nil {
		return result, err
	}
	raw, err := remote.Run(ctx, connection, command)
	if err != nil {
		return result, err
	}
	if err := json.Unmarshal([]byte(raw), &result); err != nil {
		return result, errors.New("invalid working tree response")
	}
	if result.Diff != nil {
		diff := result.Diff
		diff.ID = fmt.Sprintf("worktree-%x", sha256.Sum256([]byte(raw)))
		diff.AgentID = record.ID
		diff.CreatedAt = time.Now().UTC()
	}
	return result, nil
}
