package agent

import (
	"database/sql"
	"errors"
	"strings"
	"unicode/utf8"

	"github.com/lklehnert/zentrale/domain"
)

type ConversationOptions struct {
	Name, WorkspaceID string
	Choice            domain.ModelChoice
	Sources           []domain.TaskSource
	SeparateWorktree  bool
}

func (opts ConversationOptions) agent(user string) domain.Agent {
	name := strings.TrimSpace(opts.Name)
	chat := domain.Agent{
		ID: NewID(), Role: "main", Status: "idle", Name: name, ProjectID: opts.WorkspaceID,
		ProviderID: opts.Choice.ProviderID, ModelID: opts.Choice.ModelID, ReasoningLevel: opts.Choice.ReasoningLevel,
		TaskSources: opts.Sources,
	}
	if chat.ProjectID == "" {
		chat.ChatOwnerID, chat.ChatNamed = user, name != ""
	} else if opts.SeparateWorktree {
		chat.TaskWorktreeID = chat.ID
	}
	if name == "" {
		chat.Name = defaultShortChatName
	}
	return chat
}

// The default is an independent conversation. Reusing an imported directory
// requires write access to every chat on that disk, even for an administrator.
func (engine *Engine) CreateConversation(user string, opts ConversationOptions) (domain.Agent, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	owner := user
	if opts.WorkspaceID != "" {
		if err := engine.projectEnvironmentAvailable(opts.WorkspaceID); err != nil {
			return domain.Agent{}, err
		}
		workspace, access, _, err := engine.Store.WorkspaceForUser(user, opts.WorkspaceID, false)
		if err != nil || !access.CanWrite() {
			return domain.Agent{}, errConversationUnavailable
		}
		owner = workspace.Owner()
	} else if opts.SeparateWorktree {
		return domain.Agent{}, errors.New("a separate worktree requires a shared checkout")
	}
	if opts.Choice != (domain.ModelChoice{}) && (opts.Choice.ProviderID == "" || opts.Choice.ModelID == "") {
		return domain.Agent{}, errors.New("select a model")
	}
	if opts.WorkspaceID != "" || opts.Choice != (domain.ModelChoice{}) {
		choice, err := engine.resolveChoiceWithDefaults(owner, opts.Choice, "main", owner == user)
		if err != nil {
			return domain.Agent{}, err
		}
		opts.Choice = choice
	}
	chat := opts.agent(user)
	if err := validateConversationName(chat.Name); err != nil {
		return domain.Agent{}, err
	}
	if err := engine.Store.InsertConversation(user, owner, chat); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			err = errConversationUnavailable
		}
		return domain.Agent{}, err
	}
	engine.Emit("agent", chat.ID, chat)
	return chat, nil
}

func validateConversationName(name string) error {
	if name == "" || utf8.RuneCountInString(name) > 200 || strings.ContainsAny(name, "\x00\r\n") {
		return errors.New("conversation name must contain 1–200 characters without line breaks")
	}
	return nil
}

func (engine *Engine) RenameAgent(agentID, name string) error {
	name = strings.TrimSpace(name)
	if err := validateConversationName(name); err != nil {
		return err
	}

	engine.configMu.Lock()
	defer engine.configMu.Unlock()

	var record domain.Agent
	if err := engine.Store.Load("agent", agentID, &record); err != nil {
		return err
	}

	engine.mu.Lock()
	busy := engine.running[agentID] != nil || record.Status == "running" || record.Status == "waiting"
	engine.mu.Unlock()

	if busy {
		return errors.New("stop the agent before renaming the conversation")
	}

	fields := map[string]any{"name": name}
	var err error
	if record.ChatOwnerID != "" {
		fields["chatNamed"] = true
		err = engine.Store.PatchShortChat(agentID, fields)
	} else {
		err = engine.Store.Patch("agent", agentID, fields)
	}
	if err != nil {
		return err
	}

	engine.Emit("resources", agentID, nil)

	return nil
}

// A new conversation gets a useful title from its first instruction without a
// separate naming form or an extra model request. Explicit names stay intact.
func (engine *Engine) nameFirstConversation(record *domain.Agent, text string) error {
	// Attachment-only messages do not invent a task/title or erase the default.
	if strings.TrimSpace(text) == "" {
		return nil
	}
	if record.ChatOwnerID != "" {
		if record.ChatNamed || record.Name != defaultShortChatName {
			return nil
		}
	} else if record.Name != "Neue Unterhaltung" && record.Name != "New conversation" {
		return nil
	}

	rows, err := engine.Store.List("message", &record.ID, 1, 0)
	if err != nil || len(rows) != 0 {
		return err
	}

	title := []rune(strings.Join(strings.Fields(text), " "))
	if len(title) > 70 {
		title = append(title[:69], '…')
	}

	record.Name = string(title)

	return nil
}
