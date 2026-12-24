package agent

import (
	"encoding/json"
	"errors"
	"strings"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

type ShortChatSettings struct {
	RetentionDays  int    `json:"retentionDays"`
	VMLifetimeDays int    `json:"vmLifetimeDays"`
	VMTarget       string `json:"vmTarget,omitempty"`
}

// Persist the target in its existing format so previously selected workspaces remain reachable.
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
	return settings.displaySettings(), err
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
	if settings.VMTarget != "" && settings.VMTarget != saved.displaySettings().VMTarget {
		if err := engine.setShortChatVMTarget(&saved, settings.VMTarget, ""); err != nil {
			return settings, err
		}
	}
	settings.VMTarget = ""
	saved.ShortChatSettings = settings
	return saved.displaySettings(), engine.Store.SetSetting("short_chat_execution", JSON(saved))
}

func (settings shortChatExecutionSettings) displaySettings() ShortChatSettings {
	result := settings.ShortChatSettings
	switch {
	case settings.Local:
		result.VMTarget = "local"
	case settings.MachineID != "":
		result.VMTarget = "machine:" + settings.MachineID
	case settings.PoolID != "":
		result.VMTarget = "pool:" + settings.PoolID
	default:
		result.VMTarget = "disabled"
	}
	return result
}

func (engine *Engine) setShortChatVMTarget(settings *shortChatExecutionSettings, target, owner string) error {
	settings.Local, settings.MachineID, settings.PoolID = false, "", ""
	kind, id, _ := strings.Cut(target, ":")
	switch {
	case target == "disabled":
		return nil
	case target == "local":
		settings.Local = true
		return nil
	case kind == "machine" && id != "" && !strings.Contains(id, "/"):
		if err := engine.Remote.Connector.RequireWorkTarget(id); err != nil {
			return err
		}
		machine, err := engine.Remote.Connector.Machine(id)
		if err != nil {
			return err
		}
		if _, err := remote.ChatMachineFor(machine, owner); err != nil {
			return err
		}
		settings.MachineID = id
		return nil
	case kind == "pool" && id != "":
		var pool domain.Pool
		if err := engine.Store.Load("pool", id, &pool); err != nil {
			return err
		}
		if pool.OwnerID != "" && pool.OwnerID != owner {
			return errors.New("shared short chats require a global pool")
		}
		for _, eligible := range remote.ShortChatPoolMembers(pool) {
			if eligible {
				settings.PoolID = id
				return nil
			}
		}
		return errors.New("the pool has no short-chat MicroVM target")
	default:
		return errors.New("select a valid short-chat VM target")
	}
}
