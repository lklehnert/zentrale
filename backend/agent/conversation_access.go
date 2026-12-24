package agent

/*
#include "libzentrale_engine.h"
#include <stdbool.h>
bool zentrale_target(_GoString_ user, bool admin, bool granted, _GoString_ owner);
char *zentrale_repositories(_GoString_ old, _GoString_ url, bool remove, bool writable);
bool zentrale_git_path(_GoString_ path);
char *zentrale_review(_GoString_ request, bool writable);
void zentrale_free(char *);
*/
import "C"

import (
	"errors"
	"net/url"
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

func HasTarget(user domain.User, owner string, granted bool) bool {
	return !user.Disabled && bool(C.zentrale_target(user.ID, C.bool(user.IsAdmin()), C.bool(granted), owner))
}

func (engine *Engine) CanUseTarget(user domain.User, kind, id string) bool {
	owner, granted, err := engine.Store.TargetAccess(user.ID, kind, id)
	return err == nil && HasTarget(user, owner, granted)
}

// Only the owner can change a running agent's future capabilities.
func (engine *Engine) configureChat(owner, id string, change func(*domain.Agent) (map[string]any, error)) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	record, access, err := engine.Store.ConversationHeader(owner, id, "")
	if err != nil || record.ProjectID != "" || access.Permission != "owner" {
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

func (engine *Engine) chatExecution(chat domain.Agent) (ShortChatSettings, error) {
	settings, err := engine.ShortChatSettings()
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
	if !engine.CanUseTarget(user.User, kind, id) {
		return settings, denied
	}
	settings.VMTarget = target
	return settings, engine.validateChatTarget(settings, user.ID)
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

func validGitReviewPath(path string) bool { return bool(C.zentrale_git_path(path)) }

func (request WorkspaceGitRequest) validate(writable bool) error {
	if failure := C.zentrale_review(JSON(request), C.bool(writable)); failure != nil {
		defer C.zentrale_free(failure)
		return errors.New(C.GoString(failure))
	}
	return nil
}
