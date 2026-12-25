package webapi

import (
	"errors"
	"reflect"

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

// Only disclose the caller's own permission for this conversation.
func (builder *schemaBuilder) conversationField(queries graphql.Fields) *graphql.Field {
	server := builder.server
	fields := graphql.Fields{
		"permission":    {Type: graphql.NewNonNull(graphql.String)},
		"archived":      {Type: graphql.NewNonNull(graphql.Boolean)},
		"workspaceName": {Type: graphql.NewNonNull(graphql.String)},
	}
	builder.addTranscriptFields(queries, fields)
	return &graphql.Field{
		Type: graphql.NewObject(graphql.ObjectConfig{Name: "Conversation", Fields: fields}),
		Args: graphql.FieldConfigArgument{
			"id":     {Type: graphql.NewNonNull(graphql.String)},
			"legacy": {Type: graphql.String, DefaultValue: ""},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			legacy, _ := params.Args["legacy"].(string)
			agent, access, err := server.Store.ConversationHeader(state(params.Context).user.ID, params.Args["id"].(string), legacy)
			if err != nil {
				return nil, errProjectUnavailable
			}
			row := mapOf(agent)
			result := map[string]any{"agentId": agent.ID, "agent": row, "permission": access.Permission, "archived": access.Archived, "workspaceName": access.WorkspaceName}
			server.applyLiveAgentStatus(row)
			return result, nil
		}),
	}
}

func (builder *schemaBuilder) addTranscriptFields(queries, fields graphql.Fields) {
	server := builder.server
	fields["agent"] = &graphql.Field{Type: builder.output(reflect.TypeFor[domain.Agent]())}
	for name, original := range map[string]string{
		"messages": "recentMessages", "goal": "goal", "agentInputs": "agentInputs",
		"agentRunState": "agentRunState", "conversationModels": "conversationModels",
	} {
		// Both parents select the agent through ConversationHeader. Bind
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

// conversationBootstrapField combines project selection and compact transcript
// loading into one authenticated request. Explicit agent selections must belong
// to the requested project before any nested transcript resolver is invoked.
func (builder *schemaBuilder) conversationBootstrapField(queries graphql.Fields) *graphql.Field {
	server := builder.server
	fields := graphql.Fields{
		"project":       {Type: graphql.NewNonNull(builder.output(reflect.TypeFor[domain.Project]()))},
		"agents":        {Type: graphql.NewNonNull(graphql.NewList(graphql.NewNonNull(builder.output(reflect.TypeFor[domain.Agent]()))))},
		"machineName":   {Type: graphql.NewNonNull(graphql.String)},
		"sandboxMode":   {Type: graphql.NewNonNull(graphql.String)},
		"sandboxStatus": {Type: builder.output(reflect.TypeFor[domain.SandboxStatus]())},
	}
	builder.addTranscriptFields(queries, fields)
	fields["modelDefaults"] = &graphql.Field{Type: queries["modelDefaults"].Type, Resolve: func(params graphql.ResolveParams) (any, error) {
		params.Args = map[string]any{"projectId": params.Source.(map[string]any)["projectId"]}
		return queries["modelDefaults"].Resolve(params)
	}}
	return &graphql.Field{
		Type: graphql.NewObject(graphql.ObjectConfig{Name: "ConversationBootstrap", Fields: fields}),
		Args: graphql.FieldConfigArgument{
			"projectId": {Type: graphql.NewNonNull(graphql.String)},
			"agentId":   {Type: graphql.String, DefaultValue: ""},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			projectID := params.Args["projectId"].(string)
			projectRow, deleting, err := server.visibleProject(state(params.Context).user, projectID)
			if err != nil {
				return nil, err
			}
			if deleting {
				return map[string]any{"project": projectRow, "agents": []any{}, "agentId": "", "machineName": "", "sandboxMode": ""}, nil
			}
			agentFields := []string{
				"id", "name", "role", "status", "parentId", "approverId", "projectId",
				"providerId", "modelId", "machineId", "error", "contextStart",
			}
			rows, err := server.Store.UserConversations(state(params.Context).user.ID, projectID, 500, 0, agentFields, nil)
			if err != nil {
				return nil, err
			}
			server.applyLiveAgentStatus(rows...)
			id, _ := params.Args["agentId"].(string)
			if id == "" {
				for _, row := range rows {
					if row["role"] == "main" {
						id, _ = row["id"].(string)
						break
					}
				}
			}
			var selected any
			var sandboxStatus any
			var machine map[string]any
			if id != "" {
				agent, _, err := server.Store.ConversationHeader(state(params.Context).user.ID, id, projectID)
				if err != nil || agent.ProjectID == "" {
					return nil, errors.New("agent does not belong to project")
				}
				row := mapOf(agent)
				server.applyLiveAgentStatus(row)
				selected = row
				if status := server.Engine.SandboxStatus(agent.MachineID); status != nil {
					sandboxStatus = mapOf(*status)
				}
				if agent.MachineID != "" {
					// Metadata only: never contact a host or enumerate providers.
					_ = server.Store.LoadFields("machine", agent.MachineID, &machine, []string{"name", "sandbox"})
				}
			}
			name, _ := machine["name"].(string)
			mode, _ := machine["sandbox"].(string)
			return map[string]any{"project": projectRow, "projectId": projectID, "agents": rows, "agent": selected,
				"agentId": id, "machineName": name, "sandboxMode": mode, "sandboxStatus": sandboxStatus}, nil
		}),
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
