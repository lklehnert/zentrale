package agent

import (
	"context"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"path"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

//go:embed scripts/files.py
var fileScript string

//go:embed scripts/workspace_inspection.py
var workspaceInspectionScript string

//go:embed scripts/workspace_instructions.py
var workspaceInstructionsScript string

// Include connection, VM preparation and helper I/O, not only the final read.
// Bound connection, workspace preparation and the remote read together.
const fileOperationTimeout = 60 * time.Second

func fileOperationScript(action string) string {
	if action == "read_file" {
		return fileScript
	}
	return "import sys, types\n" +
		"file_helpers = types.ModuleType('zentrale_files')\n" +
		"exec(" + JSON(fileScript) + ", file_helpers.__dict__)\n" +
		"sys.modules['zentrale_files'] = file_helpers\n" +
		"instruction_helpers = types.ModuleType('zentrale_workspace_instructions')\n" +
		"exec(" + JSON(workspaceInstructionsScript) + ", instruction_helpers.__dict__)\n" +
		"sys.modules['zentrale_workspace_instructions'] = instruction_helpers\n" + workspaceInspectionScript
}

func fileReadOptions(arguments map[string]any) (map[string]int, error) {
	offset, err := outputInteger(arguments, "offset", 1, 1, 10000000)
	if err != nil {
		return nil, err
	}

	limit, err := outputInteger(arguments, "limit", 200, 1, 2000)
	if err != nil {
		return nil, err
	}

	return map[string]int{"offset": offset, "limit": limit}, nil
}

func (engine *Engine) project(agentRecord domain.Agent) (domain.Project, error) {
	var project domain.Project
	err := engine.Store.Load("project", agentRecord.ProjectID, &project)
	if err == nil && project.ManagedWorkspace {
		var current domain.Agent
		if engine.Store.Load("agent", agentRecord.ID, &current) == nil {
			agentRecord.MachineID = current.MachineID
		}

		project.Directory, err = engine.Remote.KnownProjectDirectory(project, agentRecord.MachineID)
	}

	return project, err
}

func (engine *Engine) file(
	ctx context.Context,
	agentRecord domain.Agent,
	action string,
	args map[string]any,
) (result map[string]any, err error) {
	if action != "read_file" && action != workspaceInspectionAction {
		return nil, errors.New("unknown read-only file operation")
	}
	ctx, cancel := context.WithTimeout(ctx, fileOperationTimeout)
	defer cancel()
	phase := "environment connection"
	defer func() {
		if err != nil && errors.Is(ctx.Err(), context.DeadlineExceeded) {
			err = fmt.Errorf("%s timed out during %s: %w", action, phase, ctx.Err())
		}
	}()
	releaseEnvironment := engine.useEnvironment(agentRecord.ID)
	defer releaseEnvironment()
	options, err := fileReadOptions(args)
	if err != nil {
		return nil, err
	}

	payload := ""
	if action == workspaceInspectionAction {
		payload = JSON(args["items"])
	}
	target := stringArg(args, "machineId")
	connection, machine, project, release, err := engine.connectForInspection(ctx, agentRecord, target)
	if err != nil {
		return nil, err
	}
	defer release()
	defer connection.Close()

	filename := stringArg(args, "path")
	if filename == "" {
		filename = "."
	}

	temporaryDirectory, err := engine.temporaryDirectory(agentRecord.ID)
	if err != nil {
		return nil, err
	}
	workspace := project.Directory
	if agentRecord.TaskWorktreeID != "" {
		worktree := remote.TaskWorktreePath(agentRecord.TaskWorktreeID)
		workspace = path.Join(workspace, worktree)
		filename, err = taskFilePath(filename, worktree)
		if err != nil {
			return nil, err
		}
	}
	filenameArgument, err := filePathArgument(workspace, temporaryDirectory, filename)
	if err != nil {
		return nil, err
	}
	command := "python3 -I -c " + remote.Quote(fileOperationScript(action)) +
		" '.' \"$TMPDIR\" " + filenameArgument +
		" " + remote.Quote(action) + " '-' " + remote.Quote(JSON(options))

	phase = "workspace preparation"
	prepareInStage := remote.BuiltInMicroVMTarget(machine)
	if !prepareInStage {
		if err := prepareRemoteWorkspace(ctx, connection, project.Directory, temporaryDirectory); err != nil {
			return nil, err
		}
	}

	phase = "sandbox preparation"
	command, level, err := engine.sandboxWithRecovery(ctx, connection, machine, remote.Execution{
		AgentID:   agentRecord.ID,
		ProjectID: project.ID,
		Tooling:   action == "read_file",

		Workspace:        project.Directory,
		TaskWorktreeID:   agentRecord.TaskWorktreeID,
		TaskCheckoutPath: taskCheckoutPath(project),

		TemporaryDirectory: temporaryDirectory,
		PrepareWorkspace:   prepareInStage,

		Command: command,
	}, true)
	if err != nil {
		return nil, err
	}
	if action == workspaceInspectionAction && level != remote.SandboxMicroVM && level != remote.SandboxBubblewrap {
		return nil, errors.New("inspect_workspace requires a configured sandbox; use individually reviewed reads on this machine")
	}

	if err := engine.rememberExecutionSandbox(machine, level); err != nil {
		return nil, err
	}

	if err := engine.rememberMicroVM(agentRecord, machine, project, level); err != nil {
		return nil, err
	}

	phase = "remote helper"
	out, err := remote.RunPipe(ctx, connection, command, strings.NewReader(payload))
	if err != nil {
		return nil, fmt.Errorf("remote file operation: %w", err)
	}
	result, err = decodeFileResult(out)
	if err != nil {
		return nil, err
	}

	result["sandbox"] = level
	result["machineId"] = machine.ID

	return result, nil
}

// Only the fixed file helpers emit this private envelope. Expected operation
// failures travel over a successful helper transport, then become tool errors
// here; arbitrary subprocess output/tracebacks remain untouched by RunPipe.
func decodeFileResult(output string) (map[string]any, error) {
	var result map[string]any
	if err := json.Unmarshal([]byte(output), &result); err != nil {
		return nil, err
	}
	if result == nil {
		return nil, errors.New("invalid remote file result")
	}
	if raw, exists := result["_toolError"]; exists {
		failure, ok := raw.(map[string]any)
		code, _ := failure["code"].(string)
		message, _ := failure["message"].(string)
		if !ok || len(result) != 1 || code == "" || message == "" {
			return nil, errors.New("invalid remote file error response")
		}
		return nil, fmt.Errorf("file operation: %s [%s]", message, code)
	}
	return result, nil
}

func noSecrets(s string) bool {
	return !strings.ContainsRune(s, '\x00')
}

// Absolute guest paths must name the task's actual checkout; the managed guest
// project alias would otherwise resolve them relative to the worktree twice.
func taskFilePath(filename, worktree string) (string, error) {
	if filename != remote.ManagedGuestWorkspace && !strings.HasPrefix(filename, remote.ManagedGuestWorkspace+"/") {
		return filename, nil
	}

	guestWorktree := path.Join(remote.ManagedGuestWorkspace, worktree)
	cleaned := path.Clean(filename)
	if cleaned == guestWorktree {
		return ".", nil
	}
	if suffix, ok := strings.CutPrefix(cleaned, guestWorktree+"/"); ok {
		return "./" + suffix, nil
	}
	return "", errors.New("path leaves the task worktree")
}

// Normalize only structured file arguments, never arbitrary command strings.
// Both project and scratch symlinks are checked again by the remote helper.
func filePathArgument(workspace, temporary, filename string) (string, error) {
	if relative, err := remote.WorkspaceRelative(workspace, filename); err == nil {
		return remote.Quote(relative), nil
	}

	if strings.ContainsRune(filename, '\x00') {
		return "", errors.New("file path must not contain a NUL byte")
	}

	cleaned := path.Clean(filename)

	for _, root := range []string{temporary, remote.ManagedGuestTemporaryDirectory} {
		if root == "" {
			continue
		}

		if cleaned == root {
			return "\"$TMPDIR\"", nil
		}

		if strings.HasPrefix(cleaned, root+"/") {
			return "\"$TMPDIR\"" + remote.Quote(strings.TrimPrefix(cleaned, root)), nil
		}
	}

	return "", errors.New("path leaves the project and its managed temporary directory")
}

func agentTemporaryDirectory(agentID string) string {
	return "/tmp/zentrale-" + agentID
}
