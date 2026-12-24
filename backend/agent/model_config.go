package agent

import (
	"context"
	"database/sql"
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

	if err := engine.requireProviderScope(defaults.Main.ProviderID, ""); err != nil {
		return err
	}
	if _, err := engine.validateModelChoice(defaults.Main); err != nil {
		return err
	}
	var err error
	defaults.Main, err = engine.normalizeReasoning(defaults.Main, "main")
	if err != nil {
		return err
	}

	if err := engine.Store.SetSetting("model_defaults", JSON(defaults)); err != nil {
		return err
	}

	engine.Emit("model_defaults", "", defaults)

	return nil
}

func (engine *Engine) validateModelChoice(choice domain.ModelChoice) (domain.LanguageModel, error) {
	if choice.ProviderID == "" || choice.ModelID == "" {
		return domain.LanguageModel{}, errors.New("select a provider and one of its discovered models")
	}
	if err := engine.requireApprovedModel(choice.ProviderID, choice.ModelID); err != nil {
		return domain.LanguageModel{}, err
	}

	var provider domain.Provider
	if err := engine.Store.Load("provider", choice.ProviderID, &provider); err != nil {
		return domain.LanguageModel{}, err
	}

	if (provider.AuthMode == "device" ||
		provider.AuthMode == "browser") &&
		provider.Credential == "" &&
		provider.OAuth == nil {
		return domain.LanguageModel{}, errors.New("sign in to this provider first")
	}

	if provider.AuthMode == "oauth" && !provider.Connected {
		return domain.LanguageModel{}, errors.New("sign in to this provider first")
	}

	var model domain.LanguageModel
	if err := engine.Store.Load("model", modelResourceID(choice.ProviderID, choice.ModelID), &model); err != nil {
		return model, errors.New("selected model is not in the provider catalog; refresh available models")
	}

	return model, nil
}

func (engine *Engine) resolveChoice(choice domain.ModelChoice, role string) (domain.ModelChoice, error) {
	if choice.ProviderID != "" && choice.ModelID != "" {
		_, err := engine.validateModelChoice(choice)
		if err != nil {
			return choice, err
		}
		return engine.normalizeReasoning(choice, role)
	}

	defaults, err := engine.ModelDefaults()
	if err != nil {
		return choice, err
	}

	configured := defaults.Main

	if role == "approver" {
		configured = defaults.Approver
	}
	if choice.ReasoningLevel != "" {
		configured.ReasoningLevel = choice.ReasoningLevel
	}

	if choice.ProviderID != "" && choice.ProviderID != configured.ProviderID {
		return choice, errors.New("select an explicit model for this provider")
	}

	if _, err := engine.validateModelChoice(configured); err != nil {
		return choice, errors.New("configure a default model first")
	}

	return engine.normalizeReasoning(configured, role)
}

func (engine *Engine) normalizeReasoning(choice domain.ModelChoice, role string) (domain.ModelChoice, error) {
	if choice.ProviderID == "" || choice.ModelID == "" {
		return choice, nil
	}
	var provider domain.Provider
	if err := engine.Store.Load("provider", choice.ProviderID, &provider); err != nil {
		return choice, err
	}
	if level := choice.ReasoningLevel; level != "" && level != "default" && level != "regular" && !domain.ReasoningLevel(level) {
		return choice, errors.New("unsupported reasoning level")
	}
	model := domain.LanguageModel{ID: choice.ModelID}
	if err := engine.Store.Load("model", modelResourceID(choice.ProviderID, choice.ModelID), &model); err != nil && !errors.Is(err, sql.ErrNoRows) {
		return choice, err
	}
	choice.ReasoningLevel = domain.ResolveModelReasoningLevel(provider.Kind, model, choice.ReasoningLevel, role)
	return choice, nil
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

	model, err := engine.validateModelChoice(choice)

	return inferenceConfig{Provider: provider, Model: model, ReasoningLevel: choice.ReasoningLevel}, err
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
