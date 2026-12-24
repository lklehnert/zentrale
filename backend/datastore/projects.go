package datastore

import (
	"database/sql"
	"encoding/json"
	"errors"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

const projectMembership = `(
	coalesce(nullif(json_extract(data, '$.ownerId'), ''), ?) = ?
	OR EXISTS(SELECT 1 FROM json_each(resources.data, '$.memberIds') WHERE value=?)
)`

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
	query := `SELECT ` + projection + ` FROM resources
		WHERE kind IN ('project','project_deletion') AND ` + projectMembership + `
		ORDER BY created_at,id LIMIT ? OFFSET ?`
	args = append(args, domain.InitialUserID, userID, userID, limit, offset)
	return i.queryResources(query, args...)
}

// Shared by deep links and the directory. Malformed cross-scope records
// cannot be made visible by presenting just one of their ownership fields.
const personalConversation = `a.parent_id='' AND coalesce(a.data->>'projectId','')='' AND a.data->>'chatOwnerId'=?
    AND a.data->>'role'='main' AND coalesce(a.data->>'parentId','')=''`
const sharedConversation = `a.parent_id<>'' AND a.data->>'projectId'=p.id AND coalesce(a.data->>'chatOwnerId','')=''`

// ConversationHeader resolves a single conversation and its access scope in
// one snapshot. A legacy link may name a group without naming a conversation.
// Never use a group listing for this lookup (it may be paginated).
func (i *Instance) ConversationHeader(user, id, legacy string) (domain.Agent, *domain.Project, error) {
	var agent domain.Agent
	if user == "" || (id == "" && legacy == "") {
		return agent, nil, sql.ErrNoRows
	}
	query := `SELECT json_object(
        'id',a.id,'projectId',a.parent_id,'role',a.data->>'role','name',a.data->>'name',
        'status',a.data->>'status','error',a.data->>'error','parentId',a.data->>'parentId',
        'chatNamed',json(a.data->'chatNamed'),'chatPinned',json(a.data->'chatPinned'),
        'requireVpn',json(a.data->'requireVpn')
    ), p.data
    FROM resources AS a LEFT JOIN (
        SELECT id,data FROM resources WHERE kind='project' AND ` + projectMembership + `
    ) AS p ON a.parent_id=p.id
    WHERE a.kind='agent' AND a.id=coalesce(nullif(?,''),(
        SELECT id FROM resources INDEXED BY conversation_main WHERE kind='agent'
        AND parent_id=? AND data->>'role'='main' ORDER BY created_at,id LIMIT 1))
    AND a.data->>'id'=a.id AND (?='' OR a.parent_id=?)
    AND ((` + personalConversation + `) OR (` + sharedConversation + `))`
	var raw []byte
	var group []byte
	if err := i.readDB().QueryRow(query, domain.InitialUserID, user, user, id, legacy, legacy, legacy, user).Scan(&raw, &group); err != nil {
		return agent, nil, err
	}
	if err := json.Unmarshal(raw, &agent); err != nil || group == nil {
		return agent, nil, err
	}
	var project domain.Project
	if err := json.Unmarshal(group, &project); err != nil {
		return agent, nil, err
	}
	project.ID = agent.ProjectID
	return agent, &project, nil
}

// Both views page after the most recent metadata change, input or message.
// Each lookup seeks to a single row in the resource_parent index.
const conversationActivity = `max(
		a.created_at,
		coalesce(a.data->>'chatUpdatedAt', ''),
		coalesce((SELECT m.created_at FROM resources AS m
			WHERE m.kind='message' AND m.parent_id=a.id ORDER BY m.created_at DESC LIMIT 1), ''),
		coalesce((SELECT input.created_at FROM resources AS input
			WHERE input.kind='agent_input' AND input.parent_id=a.id ORDER BY input.created_at DESC LIMIT 1), '')
	)`

// ConversationDirectory returns only navigation metadata. The palette searches
// the whole accessible directory, independent of sidebar history pages.
func (i *Instance) ConversationDirectory(userID string, sidebar bool) ([]map[string]any, error) {
	if userID == "" {
		return nil, errors.New("invalid conversation listing")
	}

	agentScan := ""
	agentFilter := ""
	if sidebar {
		agentScan = " INDEXED BY conversation_main"
		agentFilter = " AND a.data->>'role'='main'"
	}
	query := `WITH visible_projects AS (
		SELECT id, coalesce(data->>'name', '') AS name FROM resources
		WHERE kind='project' AND ` + projectMembership + `
	), conversations AS (
		SELECT a.id, a.data->>'name' AS name, p.id AS project_id, p.name AS project_name, ` + conversationActivity + ` AS touched, a.data->>'status' AS status,
            a.data->>'role' AS role, 0 AS pinned, 1 AS named
		FROM visible_projects AS p JOIN resources AS a` + agentScan + ` ON a.kind='agent' AND a.parent_id=p.id` + agentFilter + `
		WHERE ` + sharedConversation + `
        UNION ALL
		SELECT a.id, a.data->>'name', '', '', ` + conversationActivity + `,
            a.data->>'status',a.data->>'role',coalesce(a.data->>'chatPinned',0),coalesce(a.data->>'chatNamed',0) FROM resources AS a` + agentScan + `
		WHERE a.kind='agent' AND ` + personalConversation + `
	)`
	// Limit both sections independently. Navigation must never truncate the
	// search palette, which also includes historical delegated agents.
	page := "conversations"
	if sidebar {
		query += `, sidebar AS (
			SELECT *,row_number() OVER (PARTITION BY pinned ORDER BY touched DESC,id DESC) AS position
			FROM conversations
		)`
		page = "sidebar WHERE position<=100"
	}
	query += ` SELECT json_object('id', id, 'name', coalesce(name, ''), 'projectId', project_id, 'projectName', project_name,
        'role',coalesce(role,''),'status',coalesce(status,''),'chatNamed',json(case when named=1 then 'true' else 'false' end),
        'chatPinned',json(case when pinned=1 then 'true' else 'false' end))
    FROM ` + page + ` ORDER BY pinned DESC,touched DESC,id DESC`
	return i.queryResources(query, domain.InitialUserID, userID, userID, userID)
}

func (i *Instance) ProjectHasModel(projectID, providerID, modelID string) (bool, error) {
	query := `SELECT EXISTS (SELECT 1 FROM resources WHERE kind='agent' AND parent_id=?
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
	if userID == "" || offset < 0 {
		return nil, errors.New("invalid short chat listing")
	}
	if limit <= 0 || limit > 500 {
		limit = 100
	}

	projection, args := resourceProjection(fields)
	query := `SELECT ` + projection + ` FROM resources AS a WHERE kind='agent' AND parent_id=''
		AND json_extract(data, '$.chatOwnerId')=? AND json_extract(data, '$.role')='main'`
	args = append(args, userID)
	if pinned != nil {
		query += ` AND coalesce(json_extract(data, '$.chatPinned'), 0)=?`
		args = append(args, *pinned)
	}

	query += ` ORDER BY ` + conversationActivity + ` DESC, a.id DESC LIMIT ? OFFSET ?`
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
	const query = `SELECT json_object('id',a.id) FROM resources AS a
		WHERE a.kind='agent' AND a.parent_id='' AND a.id>?
		AND coalesce(json_extract(a.data,'$.chatOwnerId'),'')<>''
		AND coalesce(json_extract(a.data,'$.projectId'),'')=''
		AND json_extract(a.data,'$.role')='main'
		AND coalesce(json_extract(a.data,'$.chatPinned'),0)=0 AND a.created_at<=?
		AND coalesce(julianday(json_extract(a.data,'$.chatUnpinnedAt')),0)<=julianday(?)
		AND NOT EXISTS (
			SELECT 1 FROM resources AS m WHERE m.parent_id=a.id AND m.created_at>?
			AND (m.kind='agent_input' OR (m.kind='message' AND json_extract(m.data,'$.role')='user'))
		)
		ORDER BY a.id
		LIMIT ?`
	return i.queryResources(query, after, cutoff, unpinnedBefore.UTC().Format(time.RFC3339Nano), cutoff, limit)
}

func (i *Instance) ShortChatVMExpired(ownerID string, cutoff time.Time) (bool, error) {
	var expired bool
	// An empty placement can be retired immediately. An older installation
	// can have a default per-user placement with no individual receipts.
	err := i.readDB().QueryRow(`WITH holders(pinned) AS (
		SELECT coalesce(a.data->>'chatPinned',0) FROM resources a
		WHERE a.kind='agent' AND a.parent_id='' AND a.data->>'role'='main'
			AND a.data->>'chatOwnerId'=?1
		UNION ALL
		SELECT coalesce(a.data->>'chatPinned',0) FROM resources w
		JOIN resources a ON a.kind='agent' AND a.id=w.parent_id
		WHERE w.kind='chat_workspace' AND w.data->>'ownerId'=?1
	)
	SELECT EXISTS(SELECT 1 FROM resources vm WHERE vm.kind='short_chat_vm_placement' AND vm.id=?1
		AND NOT EXISTS(SELECT 1 FROM holders WHERE pinned=1 OR vm.created_at>?2))`,
		ownerID, cutoff.UTC().Format("2006-01-02 15:04:05.000+00:00")).Scan(&expired)
	return expired, err
}

// A successful whole-VM removal also covers the directories in that exact
// placement. Drop all its receipts together while the owner lock is held.
func (i *Instance) RetireChatPlacement(account, member string) error {
	_, err := i.db.Exec(`DELETE FROM resources WHERE data->>'memberId'=?2 AND (
		(kind='short_chat_vm_placement' AND id=?1) OR
		(kind IN ('short_chat_cleanup','chat_workspace') AND data->>'ownerId'=?1))`, account, member)
	return err
}

func (i *Instance) ChatWorkspaceHosts() ([]string, error) {
	return queryIDs(i.readDB().Query(`SELECT DISTINCT data->>'memberId' FROM resources
		WHERE kind IN ('short_chat_vm_placement','short_chat_cleanup','chat_workspace')
		AND coalesce(data->>'memberId','')<>''`))
}

func (i *Instance) ShortChatVMOwners() ([]string, error) {
	return queryIDs(i.readDB().Query(`SELECT id FROM resources WHERE kind='short_chat_vm_placement' ORDER BY id`))
}

// ProjectActivityCandidates returns only live/recoverable agent rows in the
// user's visible projects. The web layer also checks in-memory worker state.
func (i *Instance) ProjectActivityCandidates(userID string) ([]map[string]any, error) {
	if userID == "" {
		return nil, errors.New("invalid project activity listing")
	}

	return i.queryResources(`SELECT json_object('id',a.id,'projectId',p.id,'status',json_extract(a.data,'$.status'))
		FROM resources AS a JOIN resources AS p ON p.kind='project' AND p.id=a.parent_id
		WHERE a.kind='agent' AND json_extract(a.data,'$.status') IN ('running','interrupted')
		AND coalesce(json_extract(p.data,'$.archived'),0)=0 AND (
			coalesce(nullif(json_extract(p.data,'$.ownerId'), ''), ?) = ?
			OR EXISTS(SELECT 1 FROM json_each(p.data, '$.memberIds') WHERE value=?)
		)`, domain.InitialUserID, userID, userID)
}
