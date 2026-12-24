package agent

import (
	"context"
	"errors"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

var errConversationUnavailable = errors.New("conversation not found or not available")

func (engine *Engine) accessibleConversation(userID, agentID string) (domain.Agent, error) {
	var record domain.Agent
	if err := engine.Store.Load("agent", agentID, &record); err != nil ||
		userID == "" || record.Role != "main" || record.ParentID != "" {
		return domain.Agent{}, errConversationUnavailable
	}

	if record.ChatOwnerID != "" {
		if record.ProjectID != "" || record.ChatOwnerID != userID {
			return domain.Agent{}, errConversationUnavailable
		}
	} else {
		var project domain.Project
		if record.ProjectID == "" || engine.Store.Load("project", record.ProjectID, &project) != nil ||
			!project.HasMember(userID) {
			return domain.Agent{}, errConversationUnavailable
		}
	}

	return record, nil
}

func (engine *Engine) ConversationBranches(ctx context.Context, userID, agentID string) ([]domain.Agent, error) {
	source, err := engine.accessibleConversation(userID, agentID)
	if err != nil {
		return nil, err
	}

	return engine.Store.ConversationBranches(ctx, source)
}

// The caller holds configMu. Repeat these checks after any host I/O.
func (engine *Engine) branchSource(userID, agentID string) (domain.Agent, error) {
	source, err := engine.accessibleConversation(userID, agentID)
	if err != nil {
		return domain.Agent{}, err
	}
	if source.ProjectID != "" {
		var project domain.Project
		if err := engine.Store.Load("project", source.ProjectID, &project); err != nil || !project.CanWrite(userID) {
			return domain.Agent{}, errors.New("project is shared read-only or archived")
		}
	}

	if err := engine.ctx.Err(); err != nil {
		return domain.Agent{}, err
	}

	if engine.agentRemoving(source.ID) {
		return domain.Agent{}, errAgentRemoving
	}

	if err := engine.projectEnvironmentAvailable(source.ProjectID); err != nil {
		return domain.Agent{}, err
	}

	if engine.AgentWorkerActive(source.ID) || source.Status == "running" || source.Status == "waiting" {
		return domain.Agent{}, errors.New("stop the conversation before branching")
	}

	inputs, err := engine.Store.AgentInputs(source.ID)
	if err != nil {
		return domain.Agent{}, err
	}
	for _, input := range inputs {
		if input.Status == "pending" || input.Status == "queued" || input.Status == "active" {
			return domain.Agent{}, errors.New("resolve pending inputs before branching")
		}
	}

	return source, nil
}

// BranchConversation publishes the transcript and any replacement input only
// after the short chat's private workspace has been copied.
func (engine *Engine) BranchConversation(ctx context.Context, userID, agentID, messageID string, text *string) (domain.Agent, error) {
	if text != nil && (len(*text) > 100000 || strings.ContainsRune(*text, 0)) {
		return domain.Agent{}, errors.New("edited instruction must contain at most 100000 bytes without NUL")
	}

	branchID := NewID()
	engine.configMu.Lock()
	source, err := engine.branchSource(userID, agentID)
	if err == nil && source.ChatOwnerID != "" {
		// Waiting for another chat or copying a large tree must not stall
		// unrelated users. Keep the owner's VM locked through publication.
		engine.configMu.Unlock()
		copyCtx, cancel := context.WithTimeout(ctx, 5*time.Minute)
		defer cancel()
		stop := context.AfterFunc(engine.ctx, cancel)
		defer stop()
		scope, _ := engine.shortChatWorkspace(source)
		operation := engine.shortChatOperation(scope)
		if err := operation.Lock(copyCtx); err != nil {
			return domain.Agent{}, err
		}
		defer operation.Unlock()
		if err := engine.copyShortChatWorkspace(copyCtx, source, branchID, messageID); err != nil {
			return domain.Agent{}, err
		}
		engine.configMu.Lock()
		copiedTarget := source.ExecutionTarget
		source, err = engine.branchSource(userID, agentID)
		if err == nil && source.ExecutionTarget != copiedTarget {
			err = errors.New("the execution target changed while copying the workspace")
		}
	}
	defer engine.configMu.Unlock()
	if err != nil {
		return domain.Agent{}, err
	}

	branch := domain.Agent{
		ID: branchID, ProjectID: source.ProjectID, ChatOwnerID: source.ChatOwnerID, RequireVPN: source.RequireVPN,
		ExecutionTarget: source.ExecutionTarget, Repositories: source.Repositories,
		Name: source.Name, ChatNamed: source.ChatNamed, Role: "main", Status: "idle",
		ProviderID: source.ProviderID, ModelID: source.ModelID, ReasoningLevel: source.ReasoningLevel,
		BranchParentID: source.ID, BranchRootID: source.BranchRootID,
		BranchMessageID: messageID, TaskWorktreeID: source.TaskWorktreeID,
	}
	if branch.BranchRootID == "" {
		branch.BranchRootID = source.ID
	}

	var edit *domain.AgentInput
	if text != nil {
		edit = &domain.AgentInput{
			ID: NewID(), AgentID: branch.ID, ProjectID: branch.ProjectID, Text: *text,
			Mode: "steer", Status: "pending", CreatedAt: time.Now().UTC(),
		}
	}

	branch, err = engine.Store.CreateConversationBranch(ctx, source, branch, edit)
	if err != nil {
		return domain.Agent{}, err
	}

	engine.Emit("resources", branch.ID, nil)
	if edit != nil {
		engine.wakeAcceptedInput(branch, *edit)
	}

	return branch, nil
}
