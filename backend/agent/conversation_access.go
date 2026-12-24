package agent

/*
#include "libzentrale_engine.h"
#include <stdbool.h>
bool zentrale_target(_GoString_ user, bool admin, bool granted, _GoString_ owner);
char *zentrale_repositories(_GoString_ old, _GoString_ url, bool remove, bool writable);
void zentrale_free(char *);
*/
import "C"

import (
	"encoding/json"
	"errors"
	"net/url"
	"slices"
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

func HasTarget(user domain.User, grants []string, kind, id, owner string) bool {
	return !user.Disabled && bool(C.zentrale_target(user.ID, C.bool(user.IsAdmin()), C.bool(slices.Contains(grants, kind+":"+id)), owner))
}

func (engine *Engine) TargetGrants(userID string) ([]string, error) {
	grants := []string{}
	encoded, err := engine.Store.Setting("project_targets:" + userID)
	if err != nil || encoded == "" {
		return grants, err
	}
	err = json.Unmarshal([]byte(encoded), &grants)
	return grants, err
}

// Only the owner can change a running agent's future capabilities.
func (engine *Engine) configureChat(owner, id string, change func(*domain.Agent) (map[string]any, error)) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	var record domain.Agent
	if owner == "" || engine.Store.Load("agent", id, &record) != nil || record.ChatOwnerID != owner || record.ProjectID != "" || record.Role != "main" || record.ParentID != "" {
		return errors.New("chat is unavailable")
	}
	if engine.agentRemoving(id) || engine.agentsAreBusy(map[string]bool{id: true}) {
		return errors.New("wait for the current turn to finish")
	}
	fields, err := change(&record)
	if err != nil {
		return err
	}
	return engine.patchShortChat(id, fields)
}

func (engine *Engine) SetConversationVPN(owner, id string, require bool) error {
	return engine.configureChat(owner, id, func(*domain.Agent) (map[string]any, error) {
		return map[string]any{"requireVpn": require}, nil
	})
}

func (engine *Engine) SetConversationTarget(owner, id, target string) error {
	return engine.configureChat(owner, id, func(chat *domain.Agent) (map[string]any, error) {
		chat.ExecutionTarget = target
		if _, err := engine.chatExecution(*chat); err != nil {
			return nil, err
		}
		return map[string]any{"executionTarget": target}, nil
	})
}

func (engine *Engine) ChatTargetAvailable(target, owner string) bool {
	var settings shortChatExecutionSettings
	return engine.setShortChatVMTarget(&settings, target, owner) == nil
}

func (engine *Engine) chatExecution(chat domain.Agent) (shortChatExecutionSettings, error) {
	settings, err := engine.shortChatExecutionSettings()
	target := chat.ExecutionTarget
	if err != nil || target == "" {
		return settings, err
	}
	denied := errors.New("Diese Maschine oder dieser Pool ist für diese Unterhaltung nicht verfügbar.")
	kind, id, _ := strings.Cut(target, ":")
	if (kind != "machine" && kind != "pool") || id == "" || strings.Contains(id, "/") {
		return settings, denied
	}
	user, err := engine.Store.UserAccount(chat.ChatOwnerID)
	if err != nil || user.Disabled {
		return settings, denied
	}
	grants, err := engine.TargetGrants(user.ID)
	if err != nil {
		return settings, err
	}
	var row struct {
		OwnerID string `json:"ownerId"`
	}
	if engine.Store.LoadFields(kind, id, &row, []string{"ownerId"}) != nil || !HasTarget(user.User, grants, kind, id, row.OwnerID) {
		return settings, denied
	}
	err = engine.setShortChatVMTarget(&settings, target, user.ID)
	return settings, err
}

func (engine *Engine) SetConversationRepository(owner, id, address string, remove, writable bool) error {
	return engine.configureChat(owner, id, func(chat *domain.Agent) (map[string]any, error) {
		sources, err := editRepository(chat.Repositories, address, remove, writable)
		return map[string]any{"repositories": sources}, err
	})
}

func editRepository(previous []domain.Repository, address string, remove, writable bool) ([]domain.Repository, error) {
	address = strings.TrimSpace(address)
	if strings.HasPrefix(address, "https://") {
		parsed, err := url.Parse(address)
		if err != nil || parsed.User != nil || parsed.Hostname() == "" {
			return nil, errors.New("Use a public HTTPS URL without credentials")
		}
	} else if _, _, err := agentGitURLParts(address); err != nil {
		return nil, err
	}
	result := C.zentrale_repositories(JSON(previous), address, C.bool(remove), C.bool(writable))
	if result == nil {
		return nil, errors.New("Bitte eine SSH-Adresse oder eine öffentliche HTTPS-Adresse ohne Zugangsdaten angeben. Schreibzugriff erfordert SSH.")
	}
	defer C.zentrale_free(result)
	var sources []domain.Repository
	if err := decode(C.GoString(result), &sources); err != nil {
		return nil, err
	}
	return sources, nil
}
