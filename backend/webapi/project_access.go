package webapi

import (
	"context"
	"errors"
	"net/http"
	"slices"
	"strings"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

func (server *Server) visibleProject(user domain.User, id string) (map[string]any, bool, error) {
	project, access, deleting, err := server.Store.WorkspaceForUser(user.ID, id, true)
	if err != nil {
		return nil, false, errProjectUnavailable
	}
	row := mapOf(project)
	row["permission"] = access.Permission
	if deleting {
		row["_deleting"] = true
	}
	return row, deleting, nil
}

func (server *Server) saveOwnedProject(ctx context.Context, value domain.Project) (domain.Project, error) {
	user := state(ctx).user
	previous, access, _, err := server.Store.WorkspaceForUser(user.ID, value.ID, false)
	if err != nil {
		return value, errProjectUnavailable
	}
	if access.Permission != "owner" {
		return value, errProjectOwner
	}
	if err = server.checkAccess(access, value.ID, true); err != nil {
		return value, err
	}
	value.OwnerID = previous.Owner()
	if !slices.Equal(value.MachineIDs, previous.MachineIDs) || !slices.Equal(value.PoolIDs, previous.PoolIDs) {
		if err := server.requireProjectTargets(user, value.MachineIDs, value.PoolIDs); err != nil {
			return value, err
		}
	}
	if user.ID != domain.InitialUserID && (value.RepositorySSHURL != "" || value.RepositorySSHKeyID != 0) {
		return value, errors.New("use a personal Git connection instead of a global SSH key")
	}
	if value.RepositorySSHKeyID != 0 {
		if owner, err := server.Store.SSHKeyOwner(value.RepositorySSHKeyID); err != nil || owner != "" {
			return value, errors.New("unknown global repository SSH key")
		}
	}
	if user.ID != domain.InitialUserID && !value.ManagedWorkspace {
		return value, errors.New("use a managed workspace for personal projects")
	}

	return server.Engine.UpdateWorkspace(ctx, value)
}

func (server *Server) protectProjectFields(queries, mutations graphql.Fields) {
	for _, name := range []string{"sources", "agents", "projectMove"} {
		server.projectField(queries[name], "projectId", false, false, false)
	}
	for _, field := range []*graphql.Field{queries["editorSession"], mutations["startEditor"], mutations["stopEditor"]} {
		resolve := field.Resolve
		field.Resolve = authenticated(func(p graphql.ResolveParams) (any, error) {
			agent, _ := p.Args["agentId"].(string)
			if err := server.environmentAccess(state(p.Context).user, p.Args["projectId"].(string), agent); err != nil {
				return nil, err
			}
			return resolve(p)
		})
	}
	server.projectField(queries["agent"], "id", true, false, false)
	server.agentResourceField(queries["job"], "job", false)
	server.agentResourceField(mutations["stopJob"], "job", true)
	server.agentResourceField(mutations["answerQuestion"], "question", true)

	for _, name := range []string{
		"goal", "goalHistory", "goalReviews",
		"agentInputs", "agentRunState", "agentRemovalBusy", "messages", "notes", "questions",
		"approvals", "usage", "jobs", "inferenceTraces", "usageSummary", "recentMessages", "conversationModels",
	} {
		server.projectField(queries[name], "agentId", true, false, false)
	}
	server.projectField(mutations["createAgent"], "projectId", false, true, false)
	for _, name := range []string{"resetProjectVM", "connectRepository"} {
		server.projectField(mutations[name], "projectId", false, true, true)
	}
	for _, name := range []string{
		"prompt", "submitInput", "cancelInput", "cancelGoal", "resumeInputs", "stopAgent", "renameAgent", "prepareAgent", "setConversationModel",
	} {
		server.projectField(mutations[name], "agentId", true, true, false)
	}
}

func (server *Server) agentResourceField(field *graphql.Field, kind string, write bool) {
	resolve := field.Resolve
	field.Resolve = authenticated(func(params graphql.ResolveParams) (any, error) {
		var record struct {
			AgentID string `json:"agentId"`
		}
		id, _ := params.Args["id"].(string)
		if err := server.Store.Load(kind, id, &record); err != nil {
			return nil, errProjectUnavailable
		}

		if err := server.agentAccess(state(params.Context).user, record.AgentID, write); err != nil {
			return nil, err
		}
		return resolve(params)
	})
}

var (
	errProjectUnavailable = errors.New("project not found or not available")
	errProjectArchived    = errors.New("project is archived")
	errProjectOwner       = errors.New("project owner required")
	errProjectReadOnly    = errors.New("project is shared read-only")
)

// Shared filesystems can outlive any one conversation.
func (server *Server) projectAccess(user domain.User, id string, write, ownerOnly bool) error {
	_, access, _, err := server.Store.WorkspaceForUser(user.ID, id, false)
	if err != nil {
		return errProjectUnavailable
	}
	if ownerOnly && access.Permission != "owner" {
		return errProjectOwner
	}
	return server.checkAccess(access, id, write)
}

func (server *Server) environmentAccess(user domain.User, group, id string) error {
	access, err := server.Store.EnvironmentAccess(user.ID, group, id)
	if err != nil {
		return errProjectUnavailable
	}
	return server.checkAccess(access, group, true)
}

func (server *Server) agentAccess(user domain.User, id string, write bool) error {
	group, access, err := server.Store.AgentAccess(user.ID, id, write)
	if err != nil {
		return errProjectUnavailable
	}
	return server.checkAccess(access, group, write)
}

func (server *Server) projectAgentAccess(user domain.User, id string, write bool) error {
	group, access, err := server.Store.AgentAccess(user.ID, id, true)
	if err != nil || group == "" {
		return errProjectUnavailable
	}
	return server.checkAccess(access, group, write)
}

func (server *Server) checkAccess(access datastore.ConversationAccess, group string, write bool) error {
	if write && access.Archived {
		return errProjectArchived
	}
	if write && !access.CanWrite() {
		return errProjectReadOnly
	}
	if write && group != "" && server.Engine.ProjectOperation(group).Active {
		return errors.New("a project operation is in progress")
	}
	return nil
}

func (server *Server) checkEnvironment(token, id, agent string) error {
	user, ok := server.Auth.User(token)
	if !ok {
		return reject(http.StatusUnauthorized)
	}
	if server.environmentAccess(user, id, agent) != nil {
		return reject(http.StatusNotFound)
	}
	return nil
}

// Recheck after subscribing so a revocation can't fall into the gap
// between admission and the editor or preview WebSocket being established.
func (server *Server) withEnvironment(r *http.Request, id string, next func(*http.Request) error) error {
	token := server.token(r)
	if err := server.checkEnvironment(token, id, ""); err != nil {
		return err
	}
	if !server.sameOrigin(r) {
		return reject(http.StatusForbidden)
	}
	if !strings.EqualFold(r.Header.Get("Upgrade"), "websocket") {
		return next(r)
	}
	return server.whileAuthorized(r, func() error { return server.checkEnvironment(token, id, "") }, next)
}

// Both sessions and streaming downloads recheck this exact scope after
// subscribing to revocations and whenever a resource changes.
func (server *Server) workspaceAccess(token, owner, projectID, agentID string) (agent.WorkspaceTarget, func() error, error) {
	var target agent.WorkspaceTarget
	if projectID != "" {
		check := func() error { return server.checkEnvironment(token, projectID, agentID) }
		return target, check, check()
	}
	target, err := server.Engine.ChatWorkspaceTarget(owner, agentID)
	if err != nil {
		return target, nil, reject(http.StatusNotFound)
	}
	check := func() error {
		current, ok := server.Auth.User(token)
		if !ok || current.ID != owner {
			return reject(http.StatusUnauthorized)
		}
		if now, err := server.Engine.ChatWorkspaceTarget(current.ID, agentID); err != nil || now != target {
			return reject(http.StatusNotFound)
		}
		return nil
	}
	return target, check, nil
}

func (server *Server) whileAuthorized(r *http.Request, check func() error, next func(*http.Request) error) error {
	changes, unsubscribe := server.Engine.Subscribe()
	defer unsubscribe()
	if err := check(); err != nil {
		return err
	}
	ctx, cancel := context.WithCancel(r.Context())
	defer cancel()
	go func() {
		for {
			select {
			case <-ctx.Done():
				return
			case event, open := <-changes:
				if !open || ((event.Type == "resources" || event.Type == "resource_changed") && check() != nil) {
					cancel()
					return
				}
			}
		}
	}()
	return next(r.WithContext(ctx))
}

func (server *Server) projectField(field *graphql.Field, argument string, agentID, write, ownerOnly bool) {
	guardField(field, argument, func(user domain.User, id string) error {
		if agentID {
			return server.agentAccess(user, id, write)
		}
		return server.projectAccess(user, id, write, ownerOnly)
	})
}

func guardField(field *graphql.Field, argument string, access func(domain.User, string) error) {
	resolve := field.Resolve
	field.Resolve = authenticated(func(params graphql.ResolveParams) (any, error) {
		user := state(params.Context).user
		id, _ := params.Args[argument].(string)
		if err := access(user, id); err != nil {
			return nil, err
		}

		return resolve(params)
	})
}
