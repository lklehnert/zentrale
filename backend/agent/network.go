package agent

import (
	_ "embed"
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

//go:embed scripts/git.py
var gitScript string

var ErrVPNRequired = errors.New("Diese Unterhaltung benötigt ein aktives VPN.")

func (engine *Engine) protect() (func(), error) {
	if engine.acquireVPN != nil {
		if release, err := engine.acquireVPN(); err == nil && release != nil {
			return release, nil
		}
	}
	return nil, ErrVPNRequired
}

func (engine *Engine) SetConversationVPN(owner, id string, require bool) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	var record domain.Agent
	if owner == "" || engine.Store.Load("agent", id, &record) != nil || record.ChatOwnerID != owner || record.ProjectID != "" || record.Role != "main" || record.ParentID != "" {
		return errors.New("chat is unavailable")
	}
	if engine.agentRemoving(id) || engine.agentsAreBusy(map[string]bool{id: true}) {
		return errors.New("wait for the current turn to finish")
	}
	return engine.patchShortChat(id, map[string]any{"requireVpn": require})
}
