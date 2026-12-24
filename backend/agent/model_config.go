package agent

import (
	"context"
	"errors"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providerlogin"
)

type inferenceConfig struct {
	Provider       domain.Provider
	Model          domain.LanguageModel
	ReasoningLevel string
}

func modelResourceID(providerID, modelID string) string {
	return providerID + ":" + modelID
}

func agentModelChoice(record domain.Agent) domain.ModelChoice {
	return domain.ModelChoice{
		ProviderID: record.ProviderID, ModelID: record.ModelID, ReasoningLevel: record.ReasoningLevel,
	}
}

func (engine *Engine) ModelDefaults() (domain.ModelDefaults, error) {
	encoded, err := engine.Store.Setting("model_defaults")
	if err != nil {
		return domain.ModelDefaults{}, err
	}

	if encoded == "" {
		return domain.ModelDefaults{}, nil
	}

	var defaults domain.ModelDefaults
	err = decode(encoded, &defaults)
	if err == nil {
		defaults.Main, err = engine.normalizeReasoning(defaults.Main, "main")
	}

	return defaults, err
}

func (engine *Engine) SaveModelDefaults(defaults domain.ModelDefaults) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()

	var err error
	defaults.Main, err = engine.selectModel("", "", defaults.Main, "main")
	if err != nil {
		return err
	}

	if err := engine.Store.SetSetting("model_defaults", JSON(defaults)); err != nil {
		return err
	}

	engine.Emit("model_defaults", "", defaults)

	return nil
}

func (engine *Engine) selectModel(scope, userID string, choice domain.ModelChoice, role string) (domain.ModelChoice, error) {
	if choice.ProviderID == "" || choice.ModelID == "" {
		return choice, errors.New("select a provider and one of its discovered models")
	}
	selection, err := engine.Store.ModelSelection(scope, choice)
	if err != nil {
		return choice, err
	}
	if err = selection.Check(userID); err != nil {
		return choice, err
	}
	return selection.Reasoning(choice, role)
}

func (engine *Engine) globalModel(choice domain.ModelChoice) (domain.LanguageModel, error) {
	s, err := engine.Store.ModelSelection("", choice)
	if err != nil {
		return domain.LanguageModel{}, err
	}
	if err = s.Check(""); err != nil {
		return domain.LanguageModel{}, err
	}
	return s.Model, nil
}

// Display stored defaults even if the catalog needs a refresh. Execution
// always goes through selectModel, including after a change of provider.
func (engine *Engine) normalizeReasoning(choice domain.ModelChoice, role string) (domain.ModelChoice, error) {
	if choice.ProviderID == "" || choice.ModelID == "" {
		return choice, nil
	}
	s, err := engine.Store.ModelSelection("", choice)
	if err != nil {
		return choice, err
	}
	return s.Reasoning(choice, role)
}

func (engine *Engine) inferenceConfiguration(ctx context.Context, agentRecord domain.Agent) (inferenceConfig, error) {
	choice, err := engine.recordModelChoice(agentRecord)
	if err != nil {
		return inferenceConfig{}, err
	}

	provider, err := engine.providerWithCredentials(ctx, choice.ProviderID)
	if err != nil {
		return inferenceConfig{}, err
	}

	// Refreshing credentials can take long enough for an administrator to revoke access.
	s, err := engine.Store.ModelSelection(modelScope(agentRecord), choice)
	if err != nil {
		return inferenceConfig{}, err
	}
	if err = s.Check(provider.OwnerID); err != nil {
		return inferenceConfig{}, err
	}
	return inferenceConfig{Provider: provider, Model: s.Model, ReasoningLevel: choice.ReasoningLevel}, nil
}

func (engine *Engine) providerWithCredentials(ctx context.Context, providerID string) (domain.Provider, error) {
	accountUnlock, err := engine.accountGates.LockContext(ctx, providerID)
	if err != nil {
		return domain.Provider{}, err
	}
	defer accountUnlock()

	var provider domain.Provider
	if err := engine.loadProvider(providerID, &provider); err != nil {
		return provider, err
	}

	if provider.AuthMode == "oauth" {
		if provider.OAuth == nil {
			return provider, errors.New("sign in to this provider first")
		}

		if time.Until(provider.OAuth.ExpiresAt) < time.Minute {
			tokens, err := engine.AccountLogin.RefreshGoogle(ctx, provider)
			if err != nil {
				if errors.Is(err, providerlogin.ErrGoogleReauthorization) {
					provider.OAuth = nil
					provider.CatalogStatus = "disconnected"
					if saveErr := engine.saveProvider(provider); saveErr != nil {
						return provider, saveErr
					}
				}

				return provider, err
			}

			provider.OAuth = tokens
			if err := engine.saveProvider(provider); err != nil {
				return provider, err
			}
		}
	}

	if provider.AuthMode == "device" {
		if provider.OAuth == nil {
			return provider, errors.New("sign in to this provider first")
		}

		if time.Until(provider.OAuth.ExpiresAt) < time.Minute {
			refreshed, err := engine.AccountLogin.Refresh(ctx, *provider.OAuth)
			if err != nil {
				return provider, err
			}

			if err := engine.Store.Patch("provider", providerID, map[string]any{
				"oauth": refreshed,
			}); err != nil {
				return provider, err
			}

			provider.OAuth = refreshed
		}
	}

	return provider, nil
}
