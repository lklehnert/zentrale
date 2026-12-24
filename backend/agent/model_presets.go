package agent

import (
	"errors"
	"slices"

	"github.com/lklehnert/zentrale/domain"
)

const (
	ChatModels    = "chat"
	ProjectModels = "project"
)

type ModelPresetPolicy = domain.ModelPresetPolicy

func modelScope(record domain.Agent) string {
	if record.ChatOwnerID != "" {
		return ChatModels
	}
	return ProjectModels
}

func validModelScope(scope string) bool {
	return scope == ChatModels || scope == ProjectModels
}

func (engine *Engine) ModelPresetPolicy(scope string) (ModelPresetPolicy, error) {
	policy, err := engine.storedModelPresetPolicy(scope)
	if err == nil && !policy.Configured {
		policy.Defaults, err = engine.ModelDefaults()
	}
	return policy, err
}

func (engine *Engine) storedModelPresetPolicy(scope string) (ModelPresetPolicy, error) {
	policy := ModelPresetPolicy{Presets: []domain.ModelChoice{}}
	if !validModelScope(scope) {
		return policy, errors.New("invalid model scope")
	}
	return engine.Store.ModelPolicy(scope)
}

// Merge one administrator's change into the latest policy under configMu.
func (engine *Engine) SetModelRelease(choice domain.ModelChoice, enabled, selected bool) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	policy, err := engine.ModelPresetPolicy(ChatModels)
	if err != nil {
		return err
	}
	if enabled {
		choice, err = engine.selectModel("", "", choice, "main")
		if err != nil {
			return err
		}
	}
	policy, err = domain.ReleasePolicy(JSON(policy), JSON(choice), enabled, selected)
	if err != nil {
		return err
	}
	return engine.storeReleases(ChatModels, policy)
}

func (engine *Engine) SaveModelPresetPolicy(scope string, policy ModelPresetPolicy) error {
	if !validModelScope(scope) {
		return errors.New("invalid model scope")
	}
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	if len(policy.Presets) > 1000 {
		return errors.New("select at most 1000 model presets")
	}
	for i, choice := range policy.Presets {
		normalized, err := engine.selectModel("", "", choice, "main")
		if err != nil {
			return err
		}
		policy.Presets[i] = normalized
	}
	for role, choice := range map[string]*domain.ModelChoice{"main": &policy.Defaults.Main, "approver": &policy.Defaults.Approver} {
		normalized, err := engine.normalizeReasoning(*choice, role)
		if err != nil {
			return err
		}
		*choice = normalized
	}
	policy, err := domain.ReleasePolicy(JSON(policy), "", false, false)
	if err != nil {
		return err
	}
	return engine.storeReleases(scope, policy)
}

func (engine *Engine) storeReleases(scope string, policy ModelPresetPolicy) error {
	policy.Configured = true
	if len(policy.Presets) > 1000 {
		return errors.New("select at most 1000 model presets")
	}
	if err := validatePresetDefaults(policy, policy.Defaults); err != nil {
		return err
	}
	if err := engine.Store.SaveModelPolicy(scope, policy); err != nil {
		return err
	}
	engine.Emit("model_defaults", "", nil)
	return nil
}

// Access is granted to a provider/model pair. The effort on a release is
// the initial selection only. Legacy lists may contain one row per effort.
func sameModel(a, b domain.ModelChoice) bool {
	return a.ProviderID == b.ProviderID && a.ModelID == b.ModelID
}

func Released(choices []domain.ModelChoice, c domain.ModelChoice) bool {
	return slices.ContainsFunc(choices, func(item domain.ModelChoice) bool { return sameModel(item, c) })
}

func validatePresetDefaults(policy ModelPresetPolicy, defaults domain.ModelDefaults) error {
	for _, choice := range []domain.ModelChoice{defaults.Main, defaults.Approver} {
		if choice != (domain.ModelChoice{}) && !Released(policy.Presets, choice) {
			return errors.New("a default must be one of the released model presets")
		}
	}
	return nil
}

func personalModelKey(scope, userID string) string { return "model_defaults:" + scope + ":" + userID }

func (engine *Engine) PersonalModelDefaults(scope, userID string) (domain.ModelDefaults, error) {
	var defaults domain.ModelDefaults
	if !validModelScope(scope) {
		return defaults, errors.New("invalid model scope")
	}
	encoded, err := engine.Store.Setting(personalModelKey(scope, userID))
	if err != nil || encoded == "" {
		return defaults, err
	}
	err = decode(encoded, &defaults)
	return defaults, err
}

func (engine *Engine) SavePersonalModelDefaults(scope, userID string, defaults domain.ModelDefaults) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	owner, err := engine.Store.UserAccount(userID)
	if err != nil || owner.Disabled || !owner.IsAdmin() {
		return errors.New("administrator required")
	}
	policy, err := engine.ModelPresetPolicy(scope)
	if err != nil {
		return err
	}
	defaults.Main, err = engine.personalModelDefault(policy, userID, defaults.Main, "main", true)
	if err != nil {
		return err
	}
	defaults.Approver, err = engine.personalModelDefault(policy, userID, defaults.Approver, "approver", true)
	if err != nil {
		return err
	}
	if err := engine.Store.SetSetting(personalModelKey(scope, userID), JSON(defaults)); err != nil {
		return err
	}
	engine.Emit("model_defaults", "", nil)
	return nil
}

func (engine *Engine) EffectiveModelDefaults(scope, userID string) (domain.ModelDefaults, error) {
	return engine.effectiveModelDefaults(scope, userID, true)
}

func (engine *Engine) EffectiveProjectModelDefaults(ownerID, userID string) (domain.ModelDefaults, error) {
	return engine.effectiveModelDefaults(ProjectModels, ownerID, ownerID == userID)
}

func (engine *Engine) effectiveModelDefaults(scope, userID string, allowPrivate bool) (domain.ModelDefaults, error) {
	policy, err := engine.ModelPresetPolicy(scope)
	if err != nil || userID == "" {
		return policy.Defaults, err
	}
	owner, err := engine.Store.UserAccount(userID)
	if err != nil || !owner.IsAdmin() || owner.Disabled {
		return policy.Defaults, nil
	}
	personal, err := engine.PersonalModelDefaults(scope, userID)
	if err != nil {
		return policy.Defaults, err
	}
	if choice, err := engine.personalModelDefault(policy, userID, personal.Main, "main", allowPrivate); err == nil && choice.ModelID != "" {
		policy.Defaults.Main = choice
	}
	if choice, err := engine.personalModelDefault(policy, userID, personal.Approver, "approver", allowPrivate); err == nil && choice.ModelID != "" {
		policy.Defaults.Approver = choice
	}
	return policy.Defaults, nil
}

func (engine *Engine) personalModelDefault(policy ModelPresetPolicy, userID string, choice domain.ModelChoice, role string, allowPrivate bool) (domain.ModelChoice, error) {
	if choice == (domain.ModelChoice{}) {
		return choice, nil
	}
	s, err := engine.Store.ModelSelection("", choice)
	if err != nil {
		return choice, err
	}
	if s.Owner != "" && !allowPrivate {
		return choice, errors.New("model provider is not available for this personal default")
	}
	if err := s.Check(userID); err != nil {
		return choice, err
	}
	if s.Owner != "" {
		return s.Reasoning(choice, role)
	}
	if !Released(policy.Presets, choice) && (policy.Configured || !sameModel(choice, policy.Defaults.Main) && !sameModel(choice, policy.Defaults.Approver)) {
		return choice, errors.New("a default must be one of the released model presets")
	}
	return choice, nil
}

func (engine *Engine) resolveScopedChoice(scope, userID string, choice domain.ModelChoice, role string) (domain.ModelChoice, error) {
	return engine.resolveScopedChoiceWithDefaults(scope, userID, choice, role, true)
}

func (engine *Engine) resolveScopedChoiceWithDefaults(scope, userID string, choice domain.ModelChoice, role string, allowPrivateDefault bool) (domain.ModelChoice, error) {
	if choice == (domain.ModelChoice{}) {
		defaults, err := engine.effectiveModelDefaults(scope, userID, allowPrivateDefault)
		if err != nil {
			return choice, err
		}
		choice = defaults.Main
		if role == "approver" {
			choice = defaults.Approver
		}
	}
	if !validModelScope(scope) {
		return choice, errors.New("invalid model scope")
	}
	if choice.ProviderID == "" || choice.ModelID == "" {
		policy, err := engine.storedModelPresetPolicy(scope)
		if err != nil {
			return choice, err
		}
		if policy.Configured {
			return choice, errors.New("an administrator must set a default model for this type of conversation")
		}
		defaults, err := engine.ModelDefaults()
		if err != nil {
			return choice, err
		}
		configured := defaults.Main
		if role == "approver" {
			configured = defaults.Approver
		}
		if choice.ProviderID != "" && choice.ProviderID != configured.ProviderID {
			return choice, errors.New("select an explicit model for this provider")
		}
		if choice.ReasoningLevel != "" {
			configured.ReasoningLevel = choice.ReasoningLevel
		}
		if configured.ModelID == "" {
			return choice, errors.New("configure a default model first")
		}
		choice = configured
	}
	return engine.selectModel(scope, userID, choice, role)
}

func (engine *Engine) recordModelChoice(record domain.Agent) (domain.ModelChoice, error) {
	ownerID, err := engine.modelChoiceOwner(record, record.ProviderID)
	if err != nil {
		return domain.ModelChoice{}, err
	}
	return engine.resolveScopedChoice(modelScope(record), ownerID, agentModelChoice(record), record.Role)
}

func (engine *Engine) providerOwner(providerID string) (string, error) {
	var provider domain.Provider
	err := engine.Store.LoadFields("provider", providerID, &provider, []string{"ownerId"})
	return provider.OwnerID, err
}

func (engine *Engine) modelChoiceOwner(record domain.Agent, providerID string) (string, error) {
	if record.ChatOwnerID != "" || providerID == "" {
		return record.ChatOwnerID, nil
	}
	owner, err := engine.providerOwner(providerID)
	if err != nil || owner == "" {
		return "", err
	}
	return engine.conversationOwner(record)
}
