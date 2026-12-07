package agent

import (
	"context"
	"database/sql"
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

var errConversationModelChanged = errors.New("conversation model changed during request preparation")

type conversationModelSnapshotKey struct{}

type conversationModelSnapshot struct {
	agentID string
	choice  domain.ModelChoice
}

func withConversationModelSnapshot(ctx context.Context, record domain.Agent) context.Context {
	return context.WithValue(ctx, conversationModelSnapshotKey{}, conversationModelSnapshot{
		agentID: record.ID,
		choice:  agentModelChoice(record),
	})
}

func (engine *Engine) conversationModelTarget(agentID string) (domain.Agent, error) {
	var record domain.Agent
	if err := engine.Store.Load("agent", agentID, &record); err != nil {
		return record, err
	}
	return engine.approvalRoot(record)
}

func (engine *Engine) codexReviewer(record domain.Agent, providerID string) (domain.ModelChoice, error) {
	var choice domain.ModelChoice
	err := engine.Store.Load("codex_reviewer", record.ID, &choice)
	if errors.Is(err, sql.ErrNoRows) {
		if reviewer, err := engine.familyApprover(record); record.ApproverID != "" && err == nil {
			choice = agentModelChoice(reviewer)
		} else if policy, err := engine.ModelPresetPolicy(modelScope(record)); err == nil {
			choice = policy.Defaults.Approver
		}
	}
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return domain.ModelChoice{}, err
	}
	if choice.ProviderID != providerID || choice.ModelID == "" {
		return domain.ModelChoice{}, nil
	}
	if _, err := engine.validateModelChoice(choice); err != nil {
		return domain.ModelChoice{}, nil
	}
	return choice, nil
}

func (engine *Engine) ConversationModels(agentID string) (domain.ModelDefaults, error) {
	main, err := engine.conversationModelTarget(agentID)
	if err != nil {
		return domain.ModelDefaults{}, err
	}
	current := agentModelChoice(main)
	if resolved, err := engine.recordModelChoice(main); err == nil {
		current = resolved
	}
	reviewer, err := engine.codexReviewer(main, current.ProviderID)
	return domain.ModelDefaults{Main: current, Approver: reviewer}, err
}

func (engine *Engine) SetConversationModel(agentID, role string, choice domain.ModelChoice) error {
	if role != "main" && role != "approver" {
		return errors.New("select the conversation model or Codex reviewer model")
	}
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	target, err := engine.conversationModelTarget(agentID)
	if err != nil {
		return err
	}
	if engine.agentRemoving(agentID) || engine.agentRemoving(target.ID) {
		return errAgentRemoving
	}
	if role == "approver" {
		if target.ChatOwnerID != "" {
			return errors.New("the reviewer model can be overridden in project conversations")
		}
		if choice == (domain.ModelChoice{}) {
			return engine.saveCodexReviewer(target.ID, choice)
		}
		main, err := engine.recordModelChoice(target)
		if err != nil {
			return err
		}
		if choice.ProviderID != main.ProviderID {
			return errors.New("the Codex reviewer uses the conversation's provider connection")
		}
		if _, err := engine.validateModelChoice(choice); err != nil {
			return err
		}
		// The catalog entry selects the model. Codex chooses its review effort.
		choice.ReasoningLevel = ""
		return engine.saveCodexReviewer(target.ID, choice)
	}
	if choice.ProviderID == "" || choice.ModelID == "" {
		return errors.New("select a model")
	}
	owner, err := engine.modelChoiceOwner(target, choice.ProviderID)
	if err != nil {
		return err
	}
	choice, err = engine.resolveScopedChoice(modelScope(target), owner, choice, role)
	if err != nil {
		return err
	}
	return engine.patchAgent(target.ID, map[string]any{
		"providerId": choice.ProviderID, "modelId": choice.ModelID, "reasoningLevel": choice.ReasoningLevel,
	})
}

func (engine *Engine) saveCodexReviewer(agentID string, choice domain.ModelChoice) error {
	if err := engine.Store.Save("codex_reviewer", agentID, agentID, choice); err != nil {
		return err
	}
	engine.Emit("agent", agentID, nil)
	return nil
}
