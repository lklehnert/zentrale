package agent

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"path"
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

const workspaceInspectionAction = "inspect_workspace"
const maxWorkspaceInspections = 8

type workspaceInspectionItem struct {
	Action  string `json:"action"`
	Path    string `json:"path"`
	Offset  *int   `json:"offset,omitempty"`
	Limit   *int   `json:"limit,omitempty"`
	Pattern string `json:"pattern,omitempty"`
	Glob    string `json:"glob,omitempty"`
}

func workspaceInspectionItems(request interaction) ([]workspaceInspectionItem, error) {
	if request.Network || len(request.Arguments) != 1 {
		return nil, errors.New("inspect_workspace accepts only items and runs without network access")
	}

	decoder := json.NewDecoder(strings.NewReader(JSON(request.Arguments["items"])))
	decoder.DisallowUnknownFields()
	var items []workspaceInspectionItem
	if err := decoder.Decode(&items); err != nil {
		return nil, fmt.Errorf("invalid workspace inspection items: %w", err)
	}
	if len(items) < 1 || len(items) > maxWorkspaceInspections {
		return nil, fmt.Errorf("inspect_workspace requires 1–%d items", maxWorkspaceInspections)
	}

	for index := range items {
		item := &items[index]
		if err := item.validate(); err != nil {
			return nil, fmt.Errorf("workspace inspection item %d: %w", index+1, err)
		}
	}
	return items, nil
}

func (item *workspaceInspectionItem) validate() error {
	if len(item.Path) > 512 || path.IsAbs(item.Path) || !noSecrets(item.Path) {
		return errors.New("path must be project-relative and at most 512 bytes")
	}
	for component := range strings.SplitSeq(item.Path, "/") {
		if component == ".." {
			return errors.New("parent directory references are unavailable")
		}
	}

	if item.Offset != nil && (*item.Offset < 1 || *item.Offset > 10000000) ||
		item.Limit != nil && (*item.Limit < 1 || *item.Limit > 200) {
		return errors.New("offset must be 1–10000000 and limit must be 1–200")
	}
	if len(item.Pattern) > 512 || !noSecrets(item.Pattern) || len(item.Glob) > 256 || !noSecrets(item.Glob) {
		return errors.New("pattern and glob must fit within 512 and 256 bytes")
	}

	item.Path = path.Clean(item.Path)
	switch item.Action {
	case "read":
		if item.Path == "." || item.Pattern != "" || item.Glob != "" {
			return errors.New("read requires a file path and accepts only offset and limit")
		}
	case "search", "files":
		if item.Offset != nil || (item.Action == "search") != (item.Pattern != "") {
			return errors.New("search requires a pattern; files takes no pattern; neither takes an offset")
		}
	case "instructions":
		if item.Offset != nil || item.Limit != nil || item.Pattern != "" || item.Glob != "" {
			return errors.New("instructions accepts only a relative directory")
		}
		_, err := projectRelativeDirectory(map[string]any{"path": item.Path}, "path")
		return err
	default:
		return errors.New("action must be read, search, files or instructions")
	}
	return nil
}

// Private approvers can inspect a target directly without reviewing their own
// inspection. Other roles use inspectWorkspace, which reviews the snapshot.
func (engine *Engine) workspaceSnapshot(ctx context.Context, agent domain.Agent, args map[string]any) (map[string]any, error) {
	for key := range args {
		if key != "items" && key != "machineId" {
			return nil, fmt.Errorf("unknown workspace inspection option %q", key)
		}
	}
	items, err := workspaceInspectionItems(interaction{Arguments: map[string]any{"items": args["items"]}})
	if err != nil {
		return nil, err
	}
	return engine.file(ctx, agent, workspaceInspectionAction, map[string]any{"items": items, "machineId": args["machineId"]})
}

func (engine *Engine) inspectWorkspace(ctx context.Context, agent domain.Agent, request interaction) (any, error) {
	items, err := workspaceInspectionItems(request)
	if err != nil {
		return nil, err
	}

	revision := engine.approvalRevision(agent)
	snapshot, err := engine.file(ctx, agent, workspaceInspectionAction, map[string]any{"items": items})
	if err != nil {
		return nil, err
	}
	if engine.approvalRevision(agent) != revision {
		return nil, errors.New("user instructions changed; request the workspace inspection again")
	}

	results, ok := snapshot["items"].([]any)
	if !ok || len(results) != len(items) {
		return nil, errors.New("workspace inspection returned an invalid result count")
	}
	machine, sandbox := snapshot["machineId"], snapshot["sandbox"]
	state, _ := ctx.Value(toolFeedbackKey{}).(*toolFeedback)
	var pendingItems []workspaceInspectionItem
	var pendingResults []any
	var pendingKeys [][32]byte
	for index, item := range items {
		key := sha256.Sum256([]byte(JSON([]any{workspaceInspectionAction, agent.ID, agent.ProjectID, revision, machine, sandbox, request.Justification, item, results[index]})))
		if state != nil && state.observationReviewed(key) {
			continue
		}
		pendingItems = append(pendingItems, item)
		pendingResults = append(pendingResults, results[index])
		pendingKeys = append(pendingKeys, key)
	}

	// Review only new observations, binding the decision to their exact bytes.
	// A denial still withholds the entire result from the calling agent.
	if len(pendingItems) > 0 {
		request.Arguments = map[string]any{
			"items": pendingItems, "sandbox": sandbox, "machineId": machine,
			"snapshotSha256": fmt.Sprintf("%x", sha256.Sum256([]byte(JSON(pendingResults)))),
		}
		if _, err := engine.approve(ctx, agent, request); err != nil {
			return nil, err
		}
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if engine.approvalRevision(agent) != revision {
		return nil, errors.New("user instructions changed; request the workspace inspection again")
	}
	snapshot = map[string]any{"items": results, "machineId": machine, "sandbox": sandbox}
	if len(pendingItems) == 0 {
		snapshot["observation"] = "Every result is identical to an observation already reviewed in this instruction scope. Reuse known findings for the next step or request an inspection that can provide new evidence."
	} else if state != nil {
		state.rememberObservations(pendingKeys)
	}
	return snapshot, nil
}
