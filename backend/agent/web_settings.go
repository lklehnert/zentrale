package agent

import (
	"database/sql"
	"encoding/json"
	"errors"
	"strings"
)

const webCredential = "web_research"

type WebSettings struct {
	Provider       string `json:"provider"`
	ParallelKeySet bool   `json:"parallelKeySet"`
	TinfoilKeySet  bool   `json:"tinfoilKeySet"`
}

// Only the public projection is exposed to GraphQL. Keep keys separate so
// switching the selected service can never send one provider the other's key.
type webConfig struct {
	Provider    string
	ParallelKey string
	TinfoilKey  string
}

func (cfg webConfig) public() WebSettings {
	return WebSettings{Provider: cfg.Provider, ParallelKeySet: cfg.ParallelKey != "", TinfoilKeySet: cfg.TinfoilKey != ""}
}

func (cfg webConfig) validate() error {
	switch cfg.Provider {
	case "auto":
	case "parallel":
		if cfg.ParallelKey == "" {
			return errors.New("Parallel API key required")
		}
	case "tinfoil":
		if cfg.TinfoilKey == "" {
			return errors.New("Tinfoil API key required")
		}
	default:
		return errors.New("unknown web provider")
	}
	for _, key := range []string{cfg.ParallelKey, cfg.TinfoilKey} {
		if len(key) > 4096 || strings.IndexFunc(key, func(r rune) bool { return r < '!' || r > '~' }) >= 0 {
			return errors.New("invalid web provider API key")
		}
	}
	return nil
}

func (engine *Engine) webConfig() (webConfig, error) {
	data, err := engine.Store.Credential(webCredential)
	if errors.Is(err, sql.ErrNoRows) {
		return webConfig{Provider: "auto"}, nil
	}
	if err != nil {
		return webConfig{}, err
	}
	var cfg webConfig
	if json.Unmarshal(data, &cfg) != nil || cfg.validate() != nil {
		return webConfig{}, errors.New("invalid web provider configuration")
	}
	return cfg, nil
}

func (engine *Engine) WebSettings() (WebSettings, error) {
	cfg, err := engine.webConfig()
	return cfg.public(), err
}

// Missing keys keep the previous value. An explicitly empty value removes it.
func (engine *Engine) SaveWebSettings(provider string, parallelKey, tinfoilKey *string) (WebSettings, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	cfg, err := engine.webConfig()
	if err != nil {
		return WebSettings{}, err
	}
	cfg.Provider = provider
	if parallelKey != nil {
		cfg.ParallelKey = strings.TrimSpace(*parallelKey)
	}
	if tinfoilKey != nil {
		cfg.TinfoilKey = strings.TrimSpace(*tinfoilKey)
	}
	if err := cfg.validate(); err != nil {
		return WebSettings{}, err
	}
	if err := engine.Store.SetCredential(webCredential, []byte(JSON(cfg))); err != nil {
		return WebSettings{}, err
	}
	engine.Emit("web_settings", "", nil)
	return cfg.public(), nil
}
