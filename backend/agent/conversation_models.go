package agent

import (
	"database/sql"
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

func (engine *Engine) conversationModelTarget(agentID string) (domain.Agent, error) {
	var record domain.Agent
	if err := engine.Store.Load("agent", agentID, &record); err != nil {
		return record, err
	}
	return engine.approvalRoot(record)
}

func (engine *Engine) codexReviewer(record domain.Agent, providerID string) (domain.ModelChoice, error) {
	var override domain.ModelChoice
	err := engine.Store.Load("codex_reviewer", record.ID, &override)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return domain.ModelChoice{}, err
	}
	owner, errOwner := engine.modelChoiceOwner(record, providerID)
	if errOwner != nil && providerID != "" {
		return domain.ModelChoice{}, errOwner
	}
	if errors.Is(err, sql.ErrNoRows) {
		if record.ApproverID != "" {
			if reviewer, e := engine.familyApprover(record); e == nil {
				override = agentModelChoice(reviewer)
			}
		} else {
			defaults, e := engine.EffectiveModelDefaults(modelScope(record), owner)
			if e != nil {
				return domain.ModelChoice{}, e
			}
			override = defaults.Approver
		}
	}
	// A conversation override (including an explicit reset) takes precedence.
	// Recheck grants before reusing a saved model after a policy change.
	if override.ProviderID == providerID && override.ModelID != "" {
		if choice, err := engine.resolveScopedChoice(modelScope(record), owner, override, "approver"); err == nil {
			return choice, nil
		}
	}
	main, err := engine.recordModelChoice(record)
	if err != nil || main.ModelID == "" || main.ProviderID != providerID {
		return domain.ModelChoice{}, nil
	}
	main.ReasoningLevel = "low"
	return engine.normalizeReasoning(main, "approver")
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
		owner, err := engine.modelChoiceOwner(target, choice.ProviderID)
		if err != nil {
			return err
		}
		choice, err = engine.resolveScopedChoice(modelScope(target), owner, choice, role)
		if err != nil {
			return err
		}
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
	fields := map[string]any{
		"providerId": choice.ProviderID, "modelId": choice.ModelID, "reasoningLevel": choice.ReasoningLevel,
	}
	if target.ChatOwnerID != "" {
		return engine.patchShortChat(target.ID, fields)
	}
	return engine.patchAgent(target.ID, fields)
}

func (engine *Engine) saveCodexReviewer(agentID string, choice domain.ModelChoice) error {
	if err := engine.Store.Save("codex_reviewer", agentID, agentID, choice); err != nil {
		return err
	}
	engine.Emit("agent", agentID, nil)
	return nil
}
