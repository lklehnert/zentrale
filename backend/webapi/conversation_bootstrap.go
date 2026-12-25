package webapi

import (
	"database/sql"
	"errors"
	"reflect"
	"slices"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/domain"
)

func (builder *schemaBuilder) conversationDirectoryField() *graphql.Field {
	entry := graphql.NewObject(graphql.ObjectConfig{
		Name: "ConversationDirectoryEntry",
		Fields: graphql.Fields{
			"id":          {Type: graphql.NewNonNull(graphql.String)},
			"name":        {Type: graphql.NewNonNull(graphql.String)},
			"projectId":   {Type: graphql.NewNonNull(graphql.String)},
			"projectName": {Type: graphql.NewNonNull(graphql.String)},
			"status":      {Type: graphql.NewNonNull(graphql.String)},
			"role":        {Type: graphql.NewNonNull(graphql.String)},
			"chatNamed":   {Type: graphql.NewNonNull(graphql.Boolean)},
			"chatPinned":  {Type: graphql.NewNonNull(graphql.Boolean)},
		},
	})
	return &graphql.Field{
		Type: graphql.NewNonNull(graphql.NewList(graphql.NewNonNull(entry))),
		Args: graphql.FieldConfigArgument{"sidebar": {Type: graphql.Boolean}},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			sidebar, _ := params.Args["sidebar"].(bool)
			return builder.server.Store.ConversationDirectory(state(params.Context).user.ID, sidebar)
		}),
	}
}

// All addresses select the transcript first. The optional switches for a
// shared disk are an independent projection, never the source of the ID.
func (builder *schemaBuilder) conversationField(queries graphql.Fields) *graphql.Field {
	server := builder.server
	fields := graphql.Fields{
		"permission":    {Type: graphql.NewNonNull(graphql.String)},
		"archived":      {Type: graphql.NewNonNull(graphql.Boolean)},
		"workspaceName": {Type: graphql.NewNonNull(graphql.String)},
		"workspace":     {Type: builder.output(reflect.TypeFor[domain.Project]())},
		"related":       {Type: graphql.NewNonNull(graphql.NewList(graphql.NewNonNull(builder.output(reflect.TypeFor[domain.Agent]()))))},
		"machineName":   {Type: graphql.String},
		"sandboxMode":   {Type: graphql.String},
		"sandboxStatus": {Type: builder.output(reflect.TypeFor[domain.SandboxStatus]())},
		"modelDefaults": {Type: queries["modelDefaults"].Type, Resolve: func(p graphql.ResolveParams) (any, error) {
			workspace, _ := p.Source.(map[string]any)["workspace"].(map[string]any)
			if workspace == nil || workspace["_deleting"] == true {
				return nil, nil
			}
			p.Args = map[string]any{"projectId": workspace["id"]}
			return queries["modelDefaults"].Resolve(p)
		}},
	}
	builder.addTranscriptFields(queries, fields)
	return &graphql.Field{
		Type: graphql.NewObject(graphql.ObjectConfig{Name: "Conversation", Fields: fields}),
		Args: graphql.FieldConfigArgument{
			"id":     {Type: graphql.String, DefaultValue: ""},
			"legacy": {Type: graphql.String, DefaultValue: ""},
		},
		Resolve: authenticated(server.openConversation),
	}
}

func (server *Server) openConversation(p graphql.ResolveParams) (any, error) {
	id, _ := p.Args["id"].(string)
	legacy, _ := p.Args["legacy"].(string)
	user := state(p.Context).user
	selection := requestedResourceFields(p.Info, false)
	wants := func(field string) bool { return slices.Contains(selection, field) }
	var workspace *domain.Project
	if wants("workspace") || wants("related") || wants("modelDefaults") || wants("machineName") || wants("sandboxMode") || wants("sandboxStatus") {
		workspace = new(domain.Project)
	}
	agent, access, err := server.Store.OpenConversation(user.ID, id, legacy, workspace)
	result := map[string]any{"agentId": "", "permission": access.Permission, "archived": access.Archived, "workspaceName": access.WorkspaceName, "related": []any{}}
	if err != nil {
		// A saved workspace may be empty or undergoing removal. Its owner
		// still needs progress and recovery controls, never a fallback chat.
		if legacy != "" && errors.Is(err, sql.ErrNoRows) {
			if wants("workspace") {
				row, deleting, e := server.visibleProject(user, legacy)
				if e != nil {
					return nil, e
				}
				if deleting || id == "" {
					result["workspace"], result["permission"] = row, row["permission"]
					result["archived"], result["workspaceName"] = row["archived"] == true, row["name"]
					if row["name"] == nil {
						result["workspaceName"] = ""
					}
					return result, nil
				}
			}
			if id != "" {
				return nil, unavailable("agent does not belong to project")
			}
		}
		return nil, errProjectUnavailable
	}
	row := mapOf(agent)
	server.applyLiveAgentStatus(row)
	result["agentId"], result["agent"] = agent.ID, row
	if workspace == nil || workspace.ID == "" {
		return result, nil
	}
	shared := mapOf(workspace)
	shared["permission"] = access.Permission
	result["workspace"] = shared
	if wants("related") {
		rows, err := server.Store.UserConversations(user.ID, workspace.ID, 500, 0, []string{
			"id", "name", "role", "status", "parentId", "approverId", "projectId", "providerId", "modelId", "machineId", "error", "contextStart",
		}, nil)
		if err != nil {
			return nil, err
		}
		server.applyLiveAgentStatus(rows...)
		result["related"] = rows
	}
	if wants("sandboxStatus") {
		if status := server.Engine.SandboxStatus(agent.MachineID); status != nil {
			result["sandboxStatus"] = mapOf(*status)
		}
	}
	if agent.MachineID != "" && (wants("machineName") || wants("sandboxMode")) {
		var machine map[string]any
		_ = server.Store.LoadFields("machine", agent.MachineID, &machine, []string{"name", "sandbox"})
		result["machineName"], result["sandboxMode"] = machine["name"], machine["sandbox"]
	}
	return result, nil
}

func (builder *schemaBuilder) addTranscriptFields(queries, fields graphql.Fields) {
	server := builder.server
	fields["agent"] = &graphql.Field{Type: builder.output(reflect.TypeFor[domain.Agent]())}
	for name, original := range map[string]string{
		"messages": "recentMessages", "goal": "goal", "agentInputs": "agentInputs",
		"agentRunState": "agentRunState", "conversationModels": "conversationModels",
	} {
		// The parent selects the agent through OpenConversation. Bind
		// the reader before the standalone fields gain their own access
		// guards. Nested arguments always come from the verified parent.
		root := queries[original]
		read := root.Resolve
		fields[name] = &graphql.Field{Type: root.Type, Resolve: func(params graphql.ResolveParams) (any, error) {
			source := params.Source.(map[string]any)
			id := source["agentId"].(string)
			if original == "conversationModels" {
				agent, _ := source["agent"].(map[string]any)
				if agent["role"] != "main" {
					return nil, nil
				}
			}
			if id == "" {
				if original == "recentMessages" || original == "agentInputs" {
					return []any{}, nil
				}
				return nil, nil
			}
			// Keep the child ResolveInfo: recentMessages must see the requested
			// attachment/activity/diff fields, including aliases and fragments.
			params.Args = map[string]any{"agentId": id, "beforeId": ""}
			return read(params)
		}}
	}
	fields["jobs"] = &graphql.Field{
		Type: queries["jobs"].Type,
		Resolve: func(params graphql.ResolveParams) (any, error) {
			id := params.Source.(map[string]any)["agentId"].(string)
			if id == "" {
				return []map[string]any{}, nil
			}
			return server.Store.ListStatusFields("job", id, "running", 100, 0,
				[]string{"id", "command", "status", "error", "startedAt", "machineId", "agentId", "timeoutMs"})
		},
	}
	fields["questions"] = &graphql.Field{
		Type: queries["questions"].Type,
		Resolve: func(params graphql.ResolveParams) (any, error) {
			id := params.Source.(map[string]any)["agentId"].(string)
			result := []map[string]any{}
			if id == "" {
				return result, nil
			}
			// Do not silently lose open questions beyond the first history page.
			for offset := 0; ; offset += 100 {
				rows, err := server.Store.ListStatusFields("question", id, "open", 100, offset,
					[]string{"id", "agentId", "title", "options", "mode", "status", "answer"})
				if err != nil {
					return nil, err
				}
				result = append(result, rows...)
				if len(rows) < 100 {
					return result, nil
				}
			}
		},
	}
}

// An older binary can still save "interrupted" when it exits during a rollout.
// Prefer the worker supervised by the server answering the query.
func (server *Server) applyLiveAgentStatus(rows ...map[string]any) {
	for _, row := range rows {
		id, _ := row["id"].(string)
		if row["status"] == "interrupted" && server.Engine.AgentWorkerActive(id) {
			row["status"], row["error"] = "running", ""
		}
	}
}
