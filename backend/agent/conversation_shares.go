package agent

import "errors"

func (engine *Engine) ShareConversation(chat, owner, username, permission string, related bool) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()

	group, access, err := engine.Store.AgentAccess(owner, chat, related)
	if err != nil || group == "" || access.Permission != "owner" {
		return errors.New("conversation owner required")
	}
	if err := engine.projectAvailable(group); err != nil {
		return err
	}
	account, err := engine.Store.AccountByUsername(username)
	if err != nil || (account.Disabled && permission != "") {
		return errors.New("active user not found")
	}
	if err := engine.Store.ShareConversation(chat, owner, account.ID, permission, related); err != nil {
		return err
	}
	engine.Emit("resources", "", nil)
	return nil
}
