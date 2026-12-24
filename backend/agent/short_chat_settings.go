package agent

import (
	"errors"
	"strings"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

type ShortChatSettings datastore.ShortChatSettings

func (settings ShortChatSettings) enabled() bool {
	return settings.VMTarget != "" && settings.VMTarget != "disabled"
}

func (settings ShortChatSettings) executionTarget() (machineID, poolID string) {
	if settings.VMTarget == "local" {
		return remote.LocalShortChatMachineID, ""
	}
	kind, id, _ := strings.Cut(settings.VMTarget, ":")
	switch kind {
	case "machine":
		return id, ""
	case "pool":
		return "", id
	}
	return "", ""
}

func (engine *Engine) ShortChatSettings() (ShortChatSettings, error) {
	settings, err := engine.Store.ConversationSettings()
	return ShortChatSettings(settings), err
}

func (engine *Engine) SaveShortChatSettings(settings ShortChatSettings) (ShortChatSettings, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	saved, err := engine.ShortChatSettings()
	if err != nil {
		return settings, err
	}
	if settings.VMTarget == "" {
		settings.VMTarget = saved.VMTarget
	} else if settings.VMTarget != saved.VMTarget {
		if err := engine.validateChatTarget(settings, ""); err != nil {
			return settings, err
		}
	}
	if err := engine.Store.SaveConversationSettings(datastore.ShortChatSettings(settings)); err != nil {
		return settings, err
	}
	return engine.ShortChatSettings()
}

func (engine *Engine) validateChatTarget(settings ShortChatSettings, owner string) error {
	if settings.VMTarget == "local" || settings.VMTarget == "disabled" {
		return nil
	}
	machineID, poolID := settings.executionTarget()
	switch {
	case machineID != "" && !strings.Contains(machineID, "/"):
		machine, err := engine.Remote.Connector.Machine(machineID)
		if err != nil {
			return err
		}
		_, err = remote.ChatMachineFor(machine, owner)
		return err
	case poolID != "" && !strings.Contains(poolID, "/"):
		var pool domain.Pool
		if err := engine.Store.Load("pool", poolID, &pool); err != nil {
			return err
		}
		if pool.OwnerID != "" && pool.OwnerID != owner {
			return errors.New("shared short chats require a global pool")
		}
		if !remote.ChatPoolAvailable(pool) {
			return errors.New("the pool has no short-chat MicroVM target")
		}
		return nil
	}
	return errors.New("select a valid short-chat VM target")
}
