package agent

import (
	"database/sql"
	"encoding/json"
	"errors"
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

const privateChatCredential = "private_chat_settings"

type PrivateChatSettings struct {
	Model          domain.ModelChoice `json:"model"`
	SearchProvider string             `json:"searchProvider"`
}

type privateChatConfig struct {
	PrivateChatSettings
	SearchKey string
}

func (cfg privateChatConfig) web() (webConfig, error) {
	web := webConfig{Provider: cfg.SearchProvider}
	switch cfg.SearchProvider {
	case "off":
		return web, nil
	case "parallel":
		web.ParallelKey = cfg.SearchKey
	case "tinfoil":
		web.TinfoilKey = cfg.SearchKey
	default:
		return web, errors.New("select a private search provider or disable search")
	}
	return web, web.validate()
}

func (engine *Engine) privateChatConfig() (privateChatConfig, error) {
	data, err := engine.Store.Credential(privateChatCredential)
	if errors.Is(err, sql.ErrNoRows) {
		return privateChatConfig{PrivateChatSettings: PrivateChatSettings{SearchProvider: "off"}}, nil
	}
	var cfg privateChatConfig
	if err != nil || json.Unmarshal(data, &cfg) != nil {
		return cfg, errors.New("invalid private chat settings")
	}
	return cfg, nil
}

func (engine *Engine) PrivateChatSettings() (PrivateChatSettings, error) {
	cfg, err := engine.privateChatConfig()
	return cfg.PrivateChatSettings, err
}

// The administrator separately releases one global model for private chats.
// A private chat never inherits a personal model, a regular chat default or
// automatic search. Switching providers also discards the old search key.
func (engine *Engine) SavePrivateChatSettings(settings PrivateChatSettings, key string) (PrivateChatSettings, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	if settings.Model != (domain.ModelChoice{}) {
		if err := engine.requireProviderScope(settings.Model.ProviderID, ""); err != nil {
			return settings, err
		}
		if _, err := engine.validateModelChoice(settings.Model); err != nil {
			return settings, err
		}
		model, err := engine.normalizeReasoning(settings.Model, "main")
		if err != nil {
			return settings, err
		}
		settings.Model = model
	} else if settings.SearchProvider != "off" {
		return settings, errors.New("select a private model first")
	}
	cfg := privateChatConfig{PrivateChatSettings: settings}
	if settings.SearchProvider != "off" {
		cfg.SearchKey = strings.TrimSpace(key)
		if cfg.SearchKey == "" {
			old, err := engine.privateChatConfig()
			if err != nil {
				return settings, err
			}
			if old.SearchProvider == settings.SearchProvider {
				cfg.SearchKey = old.SearchKey
			}
		}
	}
	if _, err := cfg.web(); err != nil {
		return settings, err
	}
	if err := engine.Store.SetCredential(privateChatCredential, []byte(JSON(cfg))); err != nil {
		return settings, err
	}
	engine.Emit("private_chat_settings", "", nil)
	return settings, nil
}
