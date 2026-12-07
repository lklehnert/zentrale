package agent

import (
	"context"
	"crypto/sha256"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"path"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

//go:embed scripts/files.py
var fileScript string

//go:embed scripts/patch.py
var patchScript string

//go:embed scripts/workspace_inspection.py
var workspaceInspectionScript string

//go:embed scripts/workspace_instructions.py
var workspaceInstructionsScript string

// Include connection, VM preparation and helper I/O, not only the final read.
// A stalled filesystem must not pin the agent (or its reviewer) indefinitely.
const fileOperationTimeout = 60 * time.Second

const patchPreviewAction = "preview_patch"

type reviewedPatchKey struct{}

func fileOperationScript(action string) string {
	var operation string
	switch action {
	case "apply_patch", patchPreviewAction:
		operation = patchScript
	case workspaceInspectionAction:
		operation = workspaceInspectionScript
	case workspaceInstructionsAction:
		operation = workspaceInstructionsScript
	default:
		return fileScript
	}
	// Keep helper libraries' CLIs inactive while loading the operation.
	libraries := "import sys, types\n" +
		"file_helpers = types.ModuleType('zentrale_files')\n" +
		"exec(" + JSON(fileScript) + ", file_helpers.__dict__)\n" +
		"sys.modules['zentrale_files'] = file_helpers\n"
	if action == workspaceInspectionAction {
		libraries += "instruction_helpers = types.ModuleType('zentrale_workspace_instructions')\n" +
			"exec(" + JSON(workspaceInstructionsScript) + ", instruction_helpers.__dict__)\n" +
			"sys.modules['zentrale_workspace_instructions'] = instruction_helpers\n"
	}
	return libraries + operation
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
) (map[string]any, error) {
	return engine.fileOperation(ctx, agentRecord, action, args, nil)
}

// A visual snapshot has a separate output so bytes cannot enter tool results.
func (engine *Engine) fileOperation(
	ctx context.Context,
	agentRecord domain.Agent,
	action string,
	args map[string]any,
	image *domain.AttachmentImage,
) (result map[string]any, err error) {
	ctx, cancel := context.WithTimeout(ctx, fileOperationTimeout)
	defer cancel()
	phase := "environment connection"
	defer func() {
		if err != nil && errors.Is(ctx.Err(), context.DeadlineExceeded) {
			warning := ""
			if phase == "remote helper" && action != "read_file" && action != "view_image" &&
				action != workspaceInspectionAction && action != workspaceInstructionsAction && action != patchPreviewAction {
				warning = "; changes may already have been applied: read affected files before retrying"
			}
			err = fmt.Errorf("%s timed out during %s%s: %w", action, phase, warning, ctx.Err())
		}
	}()
	releaseEnvironment := engine.useEnvironment(agentRecord.ID)
	defer releaseEnvironment()
	options, err := fileReadOptions(args)
	if err != nil {
		return nil, err
	}

	script := fileOperationScript(action)
	payload := ""

	if action == "apply_patch" || action == patchPreviewAction {
		payload = stringArg(args, "input")
		if len(payload) > 1024*1024 || !noSecrets(payload) {
			return nil, errors.New("patch exceeds 1 MiB or contains invalid characters")
		}
	} else if action == workspaceInspectionAction {
		payload = JSON(args["items"])
	} else if action == workspaceInstructionsAction {
		payload = JSON(map[string]any{"maxBytes": args["maxBytes"], "includeSkills": args["includeSkills"]})
	}

	target := stringArg(args, "machineId")
	if target != "" && action != "read_file" && action != workspaceInspectionAction {
		return nil, errors.New("machineId is available for read-only file inspection; use targeted exec for mutations")
	}

	connection, machine, project, release, err := engine.connectForJob(ctx, agentRecord, &executionRequest{
		MachineID: target,
	})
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
	var command, vmCommand, imagePath, guestImagePath string
	if image == nil {
		filenameArgument, err := filePathArgument(workspace, temporaryDirectory, filename)
		if err != nil {
			return nil, err
		}

		// File contents travel over stdin, outside both host and guest argv limits.
		command = "python3 -I -c " + remote.Quote(script) +
			" '.' \"$TMPDIR\" " + filenameArgument +
			" " + remote.Quote(action) + " '-' " + remote.Quote(JSON(options))
		if fingerprint, ok := ctx.Value(reviewedPatchKey{}).(string); action == "apply_patch" && ok {
			command += " " + remote.Quote(fingerprint)
		}
	} else {
		guestImagePath = filename
		if relative, err := remote.WorkspaceRelative(workspace, filename); err == nil && relative != "." {
			imagePath = relative
			command = workspaceFileCommand(".", imagePath, maxProjectImageBytes)
			if suffix, guestAlias := strings.CutPrefix(filename, remote.ManagedGuestWorkspace+"/"); guestAlias {
				guestImagePath = suffix
			} else if path.IsAbs(filename) {
				// Host workspace paths are also valid aliases for the project mount.
				guestImagePath = relative
			}
		}
		vmCommand = workspaceFileCommand("", guestImagePath, maxProjectImageBytes)
		if agentRecord.TaskWorktreeID != "" {
			if imagePath == "" {
				return nil, errors.New("image path must be inside the task worktree")
			}
			vmCommand = command
		}
	}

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
		Tooling:   image == nil && action != workspaceInspectionAction && action != workspaceInstructionsAction,

		Workspace:        project.Directory,
		TaskWorktreeID:   agentRecord.TaskWorktreeID,
		TaskCheckoutPath: taskCheckoutPath(project),

		TemporaryDirectory: temporaryDirectory,
		PrepareWorkspace:   prepareInStage,

		Command:   command,
		VMCommand: vmCommand,
	}, action != workspaceInstructionsAction)
	if err != nil {
		return nil, err
	}
	if action == workspaceInspectionAction && level != remote.SandboxMicroVM && level != remote.SandboxBubblewrap {
		return nil, errors.New("inspect_workspace requires a configured sandbox; use individually reviewed reads on this machine")
	}
	if action == workspaceInstructionsAction && level != remote.SandboxMicroVM && level != remote.SandboxBubblewrap {
		return nil, errors.New("workspace_instructions requires a configured sandbox; use individually reviewed reads on this machine")
	}

	if err := engine.rememberExecutionSandbox(machine, level); err != nil {
		return nil, err
	}

	if err := engine.rememberMicroVM(agentRecord, machine, project, level); err != nil {
		return nil, err
	}

	phase = "remote helper"
	if image != nil {
		if level == remote.SandboxMicroVM {
			imagePath = guestImagePath
		}
		err = streamWorkspaceFile(ctx, connection, command, maxProjectImageBytes, func(size int64, stream io.Reader) error {
			var readErr error
			*image, readErr = readProjectImage(size, stream)
			return readErr
		})
		if level == remote.SandboxMicroVM && errors.Is(err, ErrWorkspaceFileNotFound) {
			return nil, errors.New("image file not found or unreadable in the VM")
		}
		result = map[string]any{"path": imagePath}
	} else {
		out, runErr := remote.RunPipe(ctx, connection, command, strings.NewReader(payload))
		if runErr != nil {
			return nil, fmt.Errorf("remote file operation: %w", runErr)
		}

		result, err = decodeFileResult(out)
	}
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

func (engine *Engine) invalidate(agentID string) {
	engine.mu.Lock()

	delete(engine.grants, agentID)
	engine.mu.Unlock()
}

func (engine *Engine) activeGrants(ctx context.Context, agentRecord domain.Agent) ([]grant, error) {
	engine.mu.Lock()
	old := []grant{}
	for _, permission := range engine.grants[agentRecord.ID] {
		old = append(old, permission)
	}

	engine.mu.Unlock()
	active := []grant{}
	for _, permission := range old {
		readCtx, cancel := context.WithTimeout(ctx, 15*time.Second)
		data, err := engine.file(readCtx, agentRecord, "read_file", map[string]any{
			"path": permission.Path,
		})

		cancel()

		if err == nil &&
			data["sha256"] == permission.Hash &&
			data["machineId"] == permission.MachineID &&
			data["sandbox"] != "none" && permission.Revision == engine.approvalRevision(agentRecord) {
			active = append(active, permission)
		} else {
			engine.revokeReadGrant(agentRecord.ID, permission)
		}
	}

	return active, nil
}

func (engine *Engine) approvedRead(
	ctx context.Context,
	agentRecord domain.Agent,
	args map[string]any,
	justification string,
	network bool,
) (any, error) {
	revision := engine.approvalRevision(agentRecord)
	// Only the harness sees a file before approval. The bytes returned to the main
	// agent are exactly those whose digest was reviewed, including external edits.
	data, err := engine.file(ctx, agentRecord, "read_file", args)
	if err != nil {
		return nil, err
	}

	filename := stringArg(data, "path")
	hash := stringArg(data, "sha256")
	machine := stringArg(data, "machineId")
	level := stringArg(data, "sandbox")
	engine.mu.Lock()
	permission, ok := engine.grants[agentRecord.ID][filename]
	engine.mu.Unlock()

	if engine.approvalRevision(agentRecord) != revision {
		return nil, errors.New("user instructions changed; request the file again")
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}

	if !network && level != "none" && ok && permission.Hash == hash && permission.MachineID == machine && permission.Revision == revision {
		delete(data, "sha256")
		return data, nil
	}

	if ok {
		engine.revokeReadGrant(agentRecord.ID, permission)
	}

	reviewed := map[string]any{}
	for k, v := range args {
		reviewed[k] = v
	}

	reviewed["sha256"] = hash
	reviewed["sandbox"] = level
	reviewed["machineId"] = machine
	state, _ := ctx.Value(toolFeedbackKey{}).(*toolFeedback)
	reusable := state != nil && !network && hash != "" && (level == remote.SandboxMicroVM || level == remote.SandboxBubblewrap)
	var observation [32]byte
	if reusable {
		observation = sha256.Sum256([]byte(JSON([]any{"read_file", agentRecord.ID, agentRecord.ProjectID, revision, justification, reviewed, filename})))
		if state.observationReviewed(observation) {
			delete(data, "sha256")
			return data, nil
		}
	}
	blanket, err := engine.approve(
		ctx,
		agentRecord,
		interaction{
			Action:        "read_file",
			Arguments:     reviewed,
			Justification: justification,
			Network:       network,
		},
	)
	if err != nil {
		return nil, err
	}

	if engine.approvalRevision(agentRecord) != revision {
		return nil, errors.New("user instructions changed; request the file again")
	}

	if blanket && level != "none" {
		engine.rememberReadGrant(agentRecord, filename, hash, machine, revision)
	}
	if reusable {
		state.rememberObservations([][32]byte{observation})
	}

	delete(data, "sha256")

	return data, nil
}

func (engine *Engine) reviewAndApplyPatch(ctx context.Context, agent domain.Agent, request interaction) (any, error) {
	revision := engine.approvalRevision(agent)
	patch := stringArg(request.Arguments, "input")
	// Add-only patches already show their entire contents. For updates, read
	// the nearby unchanged lines once instead of paying for a reviewer round
	// to request them. Invalid hunks fail before spending a review request.
	if strings.Contains(patch, "\n*** Update File: ") {
		preview, err := engine.file(ctx, agent, patchPreviewAction, request.Arguments)
		if err != nil {
			return nil, err
		}
		fingerprint := stringArg(preview, "fingerprint")
		if fingerprint == "" {
			return nil, errors.New("patch preview did not provide a workspace fingerprint")
		}
		request.patchPreview = preview["files"]
		ctx = context.WithValue(ctx, reviewedPatchKey{}, fingerprint)
	}
	if engine.approvalRevision(agent) != revision {
		return nil, errors.New("user instructions changed; request the patch again")
	}

	if _, err := engine.approve(ctx, agent, request); err != nil {
		return nil, err
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if engine.approvalRevision(agent) != revision {
		return nil, errors.New("user instructions changed; request the patch again")
	}
	return engine.runTool(ctx, agent, request)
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
