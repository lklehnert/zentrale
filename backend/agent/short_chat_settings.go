package agent

import (
	"encoding/json"
	"errors"

	"github.com/lklehnert/zentrale/remote"
)

type ShortChatSettings struct {
	RetentionDays  int `json:"retentionDays"`
	VMLifetimeDays int `json:"vmLifetimeDays"`
}

// Keep the saved target for access to workspaces provisioned before Codex.
type shortChatExecutionSettings struct {
	ShortChatSettings
	MachineID string `json:"machineId"`
	PoolID    string `json:"poolId"`
	Local     bool   `json:"local"`
}

const (
	defaultShortChatRetentionDays  = 45
	defaultShortChatVMLifetimeDays = 7
	maxShortChatDays               = 3650
)

func (settings ShortChatSettings) withDefaults() ShortChatSettings {
	if settings.RetentionDays == 0 {
		settings.RetentionDays = defaultShortChatRetentionDays
	}
	if settings.VMLifetimeDays == 0 {
		settings.VMLifetimeDays = defaultShortChatVMLifetimeDays
	}
	return settings
}

func (settings shortChatExecutionSettings) enabled() bool {
	return settings.Local || settings.MachineID != "" || settings.PoolID != ""
}

func (settings shortChatExecutionSettings) executionTarget() (machineID, poolID string) {
	if settings.Local {
		return remote.LocalShortChatMachineID, ""
	}
	return settings.MachineID, settings.PoolID
}

func (engine *Engine) ShortChatSettings() (ShortChatSettings, error) {
	settings, err := engine.shortChatExecutionSettings()
	return settings.ShortChatSettings, err
}

func (engine *Engine) shortChatExecutionSettings() (shortChatExecutionSettings, error) {
	settings, err := engine.loadShortChatExecutionSettings()
	if err != nil {
		return settings, err
	}
	settings.ShortChatSettings = settings.ShortChatSettings.withDefaults()
	return settings, settings.validateDays()
}

func (engine *Engine) loadShortChatExecutionSettings() (shortChatExecutionSettings, error) {
	var settings shortChatExecutionSettings
	encoded, err := engine.Store.Setting("short_chat_execution")
	if err != nil || encoded == "" {
		return settings, err
	}

	err = json.Unmarshal([]byte(encoded), &settings)
	return settings, err
}

func (settings ShortChatSettings) validateDays() error {
	if settings.RetentionDays < 1 || settings.RetentionDays > maxShortChatDays ||
		settings.VMLifetimeDays < 1 || settings.VMLifetimeDays > maxShortChatDays {
		return errors.New("short-chat retention and VM lifetime must be between 1 and 3650 days")
	}
	return nil
}

func (engine *Engine) SaveShortChatSettings(settings ShortChatSettings) (ShortChatSettings, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()

	settings = settings.withDefaults()
	if err := settings.validateDays(); err != nil {
		return settings, err
	}
	saved, err := engine.loadShortChatExecutionSettings()
	if err != nil {
		return settings, err
	}
	saved.ShortChatSettings = settings
	return settings, engine.Store.SetSetting("short_chat_execution", JSON(saved))
}
