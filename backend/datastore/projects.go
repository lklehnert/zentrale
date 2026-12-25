package datastore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

// WorkspaceForUser resolves access to the shared filesystem in one snapshot.
// No UI or policy decision depends on membership fields in a document.
func (i *Instance) WorkspaceForUser(user, id string, includeDeleting bool) (domain.Project, ConversationAccess, bool, error) {
	var p domain.Project
	var access ConversationAccess
	var deleting bool
	var data []byte
	err := i.readDB().QueryRow(layout.Conversation.Workspace, user, id, includeDeleting).Scan(&data, &access.Permission, &deleting)
	if err == nil {
		err = json.Unmarshal(data, &p)
	}
	access.Archived = p.Archived
	p.ID = id
	return p, access, deleting, err
}

// AgentAccess does not load the transcript or decode agent settings on
// every event. Shared operations require a grant for every affected chat.
func (i *Instance) AgentAccess(user, agent string, shared bool) (string, ConversationAccess, error) {
	var group string
	var access ConversationAccess
	var permission sql.NullString
	err := i.readDB().QueryRow(layout.Conversation.Access, user, agent, shared).Scan(&group, &permission, &access.Archived)
	if err == nil && !permission.Valid {
		err = sql.ErrNoRows
	}
	access.Permission = permission.String
	return group, access, err
}

func (i *Instance) EnvironmentAccess(user, group, agent string) (ConversationAccess, error) {
	var access ConversationAccess
	err := i.readDB().QueryRow(layout.Conversation.Environment, user, group, agent).Scan(&access.Permission, &access.Archived)
	return access, err
}

func (i *Instance) HasRecipients(id string, editorsOnly bool) (bool, error) {
	var shared bool
	err := i.readDB().QueryRow(layout.Conversation.HasRecipients, id, editorsOnly).Scan(&shared)
	return shared, err
}

func (i *Instance) Recipients(chat, owner string) ([]map[string]any, error) {
	return i.queryResources(layout.Conversation.Recipients, chat, owner)
}

func (i *Instance) ShareConversation(chat, owner, user, permission string, related bool) error {
	_, err := i.db.Exec(layout.Conversation.Share, chat, owner, user, permission, related)
	return err
}

// Only the selected JSON fields depend on the caller. The projection binds
// field paths as parameters and never interpolates client text into SQL.
func (i *Instance) conversationPage(query, user string, limit, offset int, fields []string, filters ...any) ([]map[string]any, error) {
	if user == "" || offset < 0 {
		return nil, errors.New("invalid conversation listing")
	}
	if limit <= 0 || limit > 500 {
		limit = 100
	}
	projection, args := resourceProjection(fields)
	args = append(args, user)
	args = append(args, filters...)
	return i.queryResources(strings.Replace(query, "@fields@", projection, 1), append(args, limit, offset)...)
}

func (i *Instance) UserProjects(user string, limit, offset int, fields []string) ([]map[string]any, error) {
	return i.conversationPage(layout.Conversation.Workspaces, user, limit, offset, fields)
}

type ConversationAccess struct {
	Permission               string
	Archived                 bool
	WorkspaceName, Directory string
}

func (access ConversationAccess) CanWrite() bool {
	return !access.Archived && (access.Permission == "owner" || access.Permission == "editor")
}

// A legacy deep link can name the first main conversation without listing
// siblings. Read the effective permission and agent in one snapshot.
func (i *Instance) ConversationHeader(user, id, legacy string) (domain.Agent, ConversationAccess, error) {
	return i.OpenConversation(user, id, legacy, nil)
}

// Only a grant covering every conversation on the disk includes metadata.
// Resolve it in the same SQLite snapshot as the selected conversation.
func (i *Instance) OpenConversation(user, id, legacy string, workspace *domain.Project) (domain.Agent, ConversationAccess, error) {
	var agent domain.Agent
	var access ConversationAccess
	if user == "" || (id == "" && legacy == "") {
		return agent, access, sql.ErrNoRows
	}
	var raw, shared []byte
	if err := i.readDB().QueryRow(layout.Conversation.Header, user, id, legacy, workspace != nil).Scan(&raw, &access.Permission, &access.Archived, &access.WorkspaceName, &access.Directory, &shared); err != nil {
		return agent, access, err
	}
	err := json.Unmarshal(raw, &agent)
	if err == nil && workspace != nil && len(shared) > 0 {
		err = json.Unmarshal(shared, workspace)
		workspace.ID = agent.ProjectID
	}
	return agent, access, err
}

// OwnedChat is the single lookup for actions restricted to standalone owners.
func (i *Instance) OwnedChat(user, id string) (domain.Agent, error) {
	var raw []byte
	var record domain.Agent
	if err := i.readDB().QueryRow(layout.Conversation.Owned, id, user).Scan(&raw); err != nil {
		return record, err
	}
	err := json.Unmarshal(raw, &record)
	return record, err
}

func (i *Instance) ExportThreads(ctx context.Context, user string, root domain.Agent) ([]domain.Agent, error) {
	return queryResourceRows[domain.Agent](ctx, i, layout.Conversation.ExportThreads, user, root.ProjectID, root.ID)
}

// ConversationDirectory returns only navigation metadata. The palette searches
// the whole accessible directory, independent of sidebar history pages.
func (i *Instance) ConversationDirectory(userID string, sidebar bool) ([]map[string]any, error) {
	if userID == "" {
		return nil, errors.New("invalid conversation listing")
	}

	query := layout.Conversation.Directory
	if sidebar {
		query = layout.Conversation.Sidebar
	}
	return i.queryResources(query, userID)
}

func (i *Instance) ProjectHasModel(projectID, providerID, modelID string) (bool, error) {
	var found bool
	err := i.readDB().QueryRow(layout.Conversation.HasModel, projectID, providerID, modelID).Scan(&found)
	return found, err
}

func (i *Instance) UserConversations(user, group string, limit, offset int, fields []string, pinned *bool) ([]map[string]any, error) {
	query := layout.Conversation.ByUser
	if group != "" {
		query = layout.Conversation.ByWorkspace
	}
	return i.conversationPage(query, user, limit, offset, fields, group, pinned, pinned)
}

// PatchShortChat records an explicit metadata change without changing creation
// time or writing an extra activity row.
func (i *Instance) PatchShortChat(id string, fields map[string]any) error {
	fields["chatUpdatedAt"] = resourceCreatedAt()
	return i.Patch("agent", id, fields)
}

// ExpiredShortChats returns a keyset page of unpinned short chats whose most
// recent message (or creation time for empty chats) predates the cutoff.
func (i *Instance) ExpiredShortChats(before, unpinnedBefore time.Time, after string, limit int) ([]map[string]any, error) {
	cutoff := before.UTC().Format(resourceTimeLayout)
	return i.queryResources(layout.Conversation.Expired, after, cutoff, unpinnedBefore.UTC().Format(time.RFC3339Nano), limit)
}

func (i *Instance) ShortChatVMExpired(ownerID string, cutoff time.Time) (bool, error) {
	var expired bool
	// An empty placement can be retired immediately. An older installation
	// can have a default per-user placement with no individual receipts.
	err := i.readDB().QueryRow(layout.Conversation.VmExpired,
		ownerID, cutoff.UTC().Format(resourceTimeLayout)).Scan(&expired)
	return expired, err
}

// A successful whole-VM removal also covers the directories in that exact
// placement. Drop all its receipts together while the owner lock is held.
func (i *Instance) RetireChatPlacement(account, member string) error {
	_, err := i.db.Exec(layout.Conversation.Retire, account, member)
	return err
}

func (i *Instance) ChatWorkspaceHosts() ([]string, error) {
	return queryIDs(i.readDB().Query(layout.Conversation.Hosts))
}

func (i *Instance) ShortChatVMOwners() ([]string, error) {
	return queryIDs(i.readDB().Query(layout.Conversation.Owners))
}

// ProjectActivityCandidates returns only live/recoverable agent rows in the
// user's visible projects. The web layer also checks in-memory worker state.
func (i *Instance) ProjectActivityCandidates(userID string) ([]map[string]any, error) {
	if userID == "" {
		return nil, errors.New("invalid project activity listing")
	}

	return i.queryResources(layout.Conversation.Activity, userID)
}
