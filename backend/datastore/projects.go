package datastore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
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
	err := i.readDB().QueryRow(`SELECT p.data,g.permission,p.kind='project_deletion'
        FROM workspace_access g JOIN shared_workspaces p ON p.kind=g.kind AND p.id=g.group_id
        WHERE g.user_id=? AND p.id=? AND (p.kind='project' OR ?) ORDER BY p.kind LIMIT 1`, user, id, includeDeleting).Scan(&data, &access.Permission, &deleting)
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
	err := i.readDB().QueryRow(layout.Access, user, agent, shared).Scan(&group, &permission, &access.Archived)
	if err == nil && !permission.Valid {
		err = sql.ErrNoRows
	}
	access.Permission = permission.String
	return group, access, err
}

func (i *Instance) EnvironmentAccess(user, group, agent string) (ConversationAccess, error) {
	var access ConversationAccess
	err := i.readDB().QueryRow(layout.Environment, user, group, agent).Scan(&access.Permission, &access.Archived)
	return access, err
}

func (i *Instance) HasRecipients(id string, editorsOnly bool) (bool, error) {
	var shared bool
	err := i.readDB().QueryRow(`SELECT EXISTS(SELECT 1 FROM conversations a
        JOIN conversation_grants g ON g.conversation_id=a.id
        WHERE a.kind='agent' AND a.parent_id=?1 AND g.permission<>'owner' AND (g.permission='editor' OR NOT ?2)
        UNION ALL SELECT 1 FROM conversation_recipients
        WHERE group_id=?1 AND (permission='editor' OR NOT ?2))`, id, editorsOnly).Scan(&shared)
	return shared, err
}

func (i *Instance) Recipients(id, owner string) ([]map[string]any, error) {
	return i.queryResources(`SELECT json_object('name',u.name,'username',u.username,
        'readOnly',json(iif(r.permission='reader','true','false')))
        FROM conversation_recipients r JOIN users u ON u.id=r.user_id
        JOIN workspace_access g ON g.kind='project' AND g.group_id=r.group_id AND g.permission='owner'
        WHERE r.group_id=? AND g.user_id=? AND r.user_id<>g.user_id ORDER BY u.username`, id, owner)
}

func (i *Instance) SetRecipient(id, user, permission string) error {
	if permission == "" {
		_, err := i.db.Exec("DELETE FROM conversation_recipients WHERE group_id=? AND user_id=?", id, user)
		return err
	}
	_, err := i.db.Exec(`INSERT INTO conversation_recipients(group_id,user_id,permission) VALUES (?,?,?)
      ON CONFLICT(group_id,user_id) DO UPDATE SET permission=excluded.permission`, id, user, permission)
	return err
}

// UserProjects pages only projects visible to this account. Filtering before
// pagination keeps other users' projects out of both the rows and their count.
func (i *Instance) UserProjects(userID string, limit, offset int, fields []string) ([]map[string]any, error) {
	if userID == "" || offset < 0 {
		return nil, errors.New("invalid project listing")
	}

	if limit <= 0 || limit > 500 {
		limit = 100
	}

	projection, args := resourceProjection(fields)
	query := `SELECT json_set(` + projection + `,'$.permission',g.permission) FROM shared_workspaces p
        JOIN workspace_access g ON g.group_id=p.id AND g.kind=p.kind
        WHERE g.user_id=? ORDER BY p.created_at,p.id LIMIT ? OFFSET ?`
	args = append(args, userID, limit, offset)
	return i.queryResources(query, args...)
}

// All chat reads use the same per-account permission, including owners.
const conversationAccess = `FROM authorized_conversations a WHERE a.user_id=?1`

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
	var agent domain.Agent
	var access ConversationAccess
	if user == "" || (id == "" && legacy == "") {
		return agent, access, sql.ErrNoRows
	}
	var raw []byte
	if err := i.readDB().QueryRow(layout.Header, user, id, legacy).Scan(&raw, &access.Permission, &access.Archived, &access.WorkspaceName, &access.Directory); err != nil {
		return agent, access, err
	}
	err := json.Unmarshal(raw, &agent)
	return agent, access, err
}

// OwnedChat is the single lookup for actions restricted to standalone owners.
func (i *Instance) OwnedChat(user, id string) (domain.Agent, error) {
	var raw []byte
	var record domain.Agent
	if err := i.readDB().QueryRow(`SELECT data FROM authorized_conversations
        WHERE id=? AND user_id=? AND parent_id='' AND permission='owner' AND owner_id=user_id`, id, user).Scan(&raw); err != nil {
		return record, err
	}
	err := json.Unmarshal(raw, &record)
	return record, err
}

func (i *Instance) ExportThreads(ctx context.Context, user string, root domain.Agent) ([]domain.Agent, error) {
	return queryResourceRows[domain.Agent](ctx, i, layout.ExportThreads, user, root.ProjectID, root.ID)
}

// ConversationDirectory returns only navigation metadata. The palette searches
// the whole accessible directory, independent of sidebar history pages.
func (i *Instance) ConversationDirectory(userID string, sidebar bool) ([]map[string]any, error) {
	if userID == "" {
		return nil, errors.New("invalid conversation listing")
	}

	return i.queryResources(directorySQL(sidebar), userID)
}

func directorySQL(sidebar bool) string {
	query := `WITH allowed AS MATERIALIZED (
        SELECT id,title AS name,parent_id AS project_id,coalesce(workspace->>'name','') AS project_name,
               touched,state AS status,role,pinned,named
        ` + conversationAccess
	// Limit both sections independently. Navigation must never truncate the
	// search palette, which also includes historical delegated agents.
	page := "allowed"
	if sidebar {
		query += ` AND role='main'), sidebar AS (
			SELECT *,row_number() OVER (PARTITION BY pinned ORDER BY touched DESC,id DESC) AS position
			FROM allowed
		)`
		page = "sidebar WHERE position<=100"
	} else {
		query += ")"
	}
	query += ` SELECT json_object('id', id, 'name', coalesce(name, ''), 'projectId', project_id, 'projectName', project_name,
        'role',coalesce(role,''),'status',coalesce(status,''),'chatNamed',json(case when named=1 then 'true' else 'false' end),
        'chatPinned',json(case when pinned=1 then 'true' else 'false' end))
    FROM ` + page + ` ORDER BY pinned DESC,touched DESC,id DESC`
	return query
}

func (i *Instance) ProjectHasModel(projectID, providerID, modelID string) (bool, error) {
	query := `SELECT EXISTS (SELECT 1 FROM conversations WHERE kind='agent' AND parent_id=?
		AND json_extract(data,'$.providerId')=?`
	args := []any{projectID, providerID}
	if modelID != "" {
		query += ` AND json_extract(data,'$.modelId')=?`
		args = append(args, modelID)
	}
	var found bool
	err := i.readDB().QueryRow(query+`)`, args...).Scan(&found)
	return found, err
}

func (i *Instance) ShortChats(userID string, limit, offset int, fields []string, pinned *bool) ([]map[string]any, error) {
	return i.UserConversations(userID, "", limit, offset, fields, pinned)
}

// Filter grants before pagination, including for links from older clients.
func (i *Instance) UserConversations(userID, group string, limit, offset int, fields []string, pinned *bool) ([]map[string]any, error) {
	if userID == "" || offset < 0 {
		return nil, errors.New("invalid conversation listing")
	}
	if limit <= 0 || limit > 500 {
		limit = 100
	}

	projection, args := resourceProjection(fields)
	query := `SELECT ` + projection + ` FROM authorized_conversations a WHERE parent_id=? AND user_id=?`
	args = append(args, group, userID)
	if group != "" {
		return i.queryResources(query+` ORDER BY created_at,id LIMIT ? OFFSET ?`, append(args, limit, offset)...)
	}
	query += ` AND permission='owner'`
	if pinned != nil {
		query += ` AND pinned=?`
		args = append(args, *pinned)
	}

	query += ` ORDER BY touched DESC, a.id DESC LIMIT ? OFFSET ?`
	return i.queryResources(query, append(args, limit, offset)...)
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
	cutoff := before.UTC().Format("2006-01-02 15:04:05.000+00:00")
	const query = `SELECT json_object('id',a.id) FROM conversations AS a
		WHERE a.kind='agent' AND a.parent_id='' AND a.id>?
		AND a.valid_owner=1
		AND a.pinned=0 AND a.created_at<=?
		AND coalesce(julianday(json_extract(a.data,'$.chatUnpinnedAt')),0)<=julianday(?)
		AND NOT EXISTS (
			SELECT 1 FROM work_queue WHERE kind='agent_input' AND parent_id=a.id AND created_at>?
            UNION ALL
            SELECT 1 FROM transcript WHERE kind='message' AND parent_id=a.id AND role='user' AND created_at>?
		)
		ORDER BY a.id
		LIMIT ?`
	return i.queryResources(query, after, cutoff, unpinnedBefore.UTC().Format(time.RFC3339Nano), cutoff, cutoff, limit)
}

func (i *Instance) ShortChatVMExpired(ownerID string, cutoff time.Time) (bool, error) {
	var expired bool
	// An empty placement can be retired immediately. An older installation
	// can have a default per-user placement with no individual receipts.
	err := i.readDB().QueryRow(`WITH holders(pinned) AS (
		SELECT a.pinned FROM conversations a
		WHERE a.kind='agent' AND a.parent_id='' AND a.role='main'
			AND a.owner_id=?1
		UNION ALL
		SELECT a.pinned FROM placements w
		JOIN conversations a ON a.kind='agent' AND a.id=w.parent_id
		WHERE w.kind='chat_workspace' AND w.account_id=?1
	)
	SELECT EXISTS(SELECT 1 FROM placements vm WHERE vm.kind='short_chat_vm_placement' AND vm.id=?1
		AND NOT EXISTS(SELECT 1 FROM holders WHERE pinned=1 OR vm.created_at>?2))`,
		ownerID, cutoff.UTC().Format("2006-01-02 15:04:05.000+00:00")).Scan(&expired)
	return expired, err
}

// A successful whole-VM removal also covers the directories in that exact
// placement. Drop all its receipts together while the owner lock is held.
func (i *Instance) RetireChatPlacement(account, member string) error {
	_, err := i.db.Exec(`DELETE FROM placements WHERE member_id=?2 AND (
		(kind='short_chat_vm_placement' AND id=?1) OR
		(kind IN ('short_chat_cleanup','chat_workspace') AND account_id=?1))`, account, member)
	return err
}

func (i *Instance) ChatWorkspaceHosts() ([]string, error) {
	return queryIDs(i.readDB().Query(`SELECT DISTINCT member_id FROM placements
		WHERE kind IN ('short_chat_vm_placement','short_chat_cleanup','chat_workspace')
		AND coalesce(member_id,'')<>''`))
}

func (i *Instance) ShortChatVMOwners() ([]string, error) {
	return queryIDs(i.readDB().Query(`SELECT id FROM placements WHERE kind='short_chat_vm_placement' ORDER BY id`))
}

// ProjectActivityCandidates returns only live/recoverable agent rows in the
// user's visible projects. The web layer also checks in-memory worker state.
func (i *Instance) ProjectActivityCandidates(userID string) ([]map[string]any, error) {
	if userID == "" {
		return nil, errors.New("invalid project activity listing")
	}

	return i.queryResources(`SELECT json_object('id',id,'projectId',parent_id,'status',state)
        FROM authorized_conversations WHERE user_id=? AND parent_id<>'' AND state IN ('running','interrupted')
        AND coalesce(workspace->>'archived',0)=0`, userID)
}
