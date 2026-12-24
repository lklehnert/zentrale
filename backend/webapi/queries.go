package webapi

import (
	"reflect"
	"slices"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

func (builder *schemaBuilder) queries() graphql.Fields {
	server := builder.server
	queries := graphql.Fields{}
	queries["poolConfiguration"] = &graphql.Field{
		Type: graphql.NewNonNull(graphql.String),
		Args: graphql.FieldConfigArgument{"poolId": {Type: graphql.NewNonNull(graphql.String)}},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			pool, yaml, err := server.Store.LoadPoolConfiguration(params.Args["poolId"].(string))
			if err != nil {
				return nil, errResourceUnavailable
			}
			if err := manageResourceScope(state(params.Context).user, pool.OwnerID); err != nil {
				return nil, err
			}
			if yaml != "" {
				return yaml, nil
			}
			return remote.FormatPoolYAML(pool)
		}),
	}
	queries["projectMove"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.ProjectMove]()),
		Args: graphql.FieldConfigArgument{"projectId": {Type: graphql.NewNonNull(graphql.String)}},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			move, err := server.Engine.ProjectMove(params.Args["projectId"].(string))
			if move == nil || err != nil {
				return nil, err
			}
			return mapOf(*move), nil
		}),
	}

	queries["goalHistory"] = &graphql.Field{
		Type: graphql.NewList(builder.output(reflect.TypeFor[domain.Goal]())),
		Args: graphql.FieldConfigArgument{"agentId": {Type: graphql.NewNonNull(graphql.String)}},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			agentID := params.Args["agentId"].(string)
			var agent domain.Agent
			if err := server.Store.Load("agent", agentID, &agent); err != nil {
				return nil, err
			}
			result := []map[string]any{}
			for offset := 0; ; offset += 500 {
				rows, err := server.Store.ListFields("goal_history", &agentID, 500, offset, requestedResourceFields(params.Info, false))
				if err != nil {
					return nil, err
				}
				result = append(result, rows...)
				if len(rows) < 500 {
					return result, nil
				}
			}
		}),
	}
	queries["goal"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.Goal]()),
		Args: graphql.FieldConfigArgument{
			"agentId": &graphql.ArgumentConfig{
				Type: graphql.NewNonNull(graphql.String),
			},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			goal, err := server.Engine.CurrentGoal(params.Args["agentId"].(string))
			if goal == nil || err != nil {
				return nil, err
			}

			return mapOf(*goal), nil
		}),
	}

	queries["agentInputs"] = &graphql.Field{
		Type: graphql.NewList(builder.output(reflect.TypeFor[domain.AgentInput]())),
		Args: graphql.FieldConfigArgument{
			"agentId": &graphql.ArgumentConfig{
				Type: graphql.NewNonNull(graphql.String),
			},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			inputs, err := server.Store.AgentInputs(params.Args["agentId"].(string))
			inputs = slices.DeleteFunc(inputs, func(input domain.AgentInput) bool { return input.Continuation })
			return mapList(inputs), err
		}),
	}

	queries["agentRunState"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.AgentRunState]()),
		Args: graphql.FieldConfigArgument{
			"agentId": &graphql.ArgumentConfig{
				Type: graphql.NewNonNull(graphql.String),
			},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			return mapOf(server.Engine.RunState(params.Args["agentId"].(string))), nil
		}),
	}
	queries["agentRemovalBusy"] = &graphql.Field{
		Type: graphql.NewNonNull(graphql.Boolean),
		Args: graphql.FieldConfigArgument{"agentId": &graphql.ArgumentConfig{Type: graphql.NewNonNull(graphql.String)}},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			return server.Engine.AgentRemovalBusy(params.Args["agentId"].(string))
		}),
	}

	queries["commitIdentity"] = &graphql.Field{
		Type: builder.output(resourceTypes["commitIdentity"]),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			identity, err := server.Engine.UserCommitIdentity(state(params.Context).user.ID)
			return mapOf(identity), err
		}),
	}

	queries["editorSession"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.EditorSession]()),
		Args: graphql.FieldConfigArgument{
			"projectId": &graphql.ArgumentConfig{Type: graphql.NewNonNull(graphql.String)},
			"agentId":   &graphql.ArgumentConfig{Type: graphql.String, DefaultValue: ""},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			session, err := server.Engine.CurrentEditor(params.Args["projectId"].(string), params.Args["agentId"].(string))
			return mapOf(session), err
		}),
	}

	queries["sandboxStatuses"] = &graphql.Field{
		Type: graphql.NewList(builder.output(reflect.TypeFor[domain.SandboxStatus]())),
		Args: scopedArgument(graphql.FieldConfigArgument{}),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			owner, err := requestedResourceScope(params)
			if err != nil {
				return nil, err
			}
			statuses, err := server.Engine.SandboxStatuses()
			rows := make([]map[string]any, 0, len(statuses))

			for _, status := range statuses {
				machine, lookupError := server.Engine.Remote.Connector.Machine(status.MachineID)
				if lookupError == nil && machine.OwnerID == owner {
					rows = append(rows, mapOf(status))
				}
			}

			return rows, err
		}),
	}

	statusType := graphql.NewObject(graphql.ObjectConfig{
		Name: "Status",
		Fields: graphql.Fields{
			"needsSetup":    &graphql.Field{Type: graphql.NewNonNull(graphql.Boolean)},
			"authenticated": &graphql.Field{Type: graphql.NewNonNull(graphql.Boolean)},
			"oidc":          {Type: graphql.NewNonNull(graphql.Boolean)},
			"user":          {Type: builder.output(reflect.TypeFor[domain.User]())},
		},
	})

	queries["status"] = &graphql.Field{
		Type: statusType,
		Resolve: func(params graphql.ResolveParams) (any, error) {
			need, err := server.Auth.NeedsSetup()
			session := state(params.Context)
			var user any
			if session.authenticated {
				user = mapOf(session.user)
			}

			return map[string]any{
				"needsSetup":    need,
				"authenticated": session.authenticated,
				"oidc":          server.Auth.OIDCIssuer != "",
				"user":          user,
			}, err
		},
	}

	collections := map[string]string{
		"machines":        "machine",
		"pools":           "pool",
		"projects":        "project",
		"sources":         "source",
		"providers":       "provider",
		"agents":          "agent",
		"messages":        "message",
		"notes":           "note",
		"questions":       "question",
		"approvals":       "approval",
		"usage":           "usage",
		"inferenceTraces": "inference_trace",
		"jobs":            "job",
		"goalReviews":     "goal_review",
	}

	for field, kind := range collections {
		parentName := ""

		switch kind {
		case "source", "agent":
			parentName = "projectId"
		case "message", "note", "question", "approval", "usage", "job", "goal_review", "inference_trace":
			parentName = "agentId"
		}

		args := graphql.FieldConfigArgument{
			"limit":  &graphql.ArgumentConfig{Type: graphql.Int, DefaultValue: 100},
			"offset": &graphql.ArgumentConfig{Type: graphql.Int, DefaultValue: 0},
		}

		if parentName != "" {
			args[parentName] = &graphql.ArgumentConfig{Type: graphql.NewNonNull(graphql.String)}
		}
		scoped := kind == "machine" || kind == "pool" || kind == "provider"
		if scoped {
			scopedArgument(args)
		}

		queries[field] = &graphql.Field{
			Type: graphql.NewList(builder.output(resourceTypes[kind])),
			Args: args,
			Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
				var parent *string

				if parentName != "" {
					value := params.Args[parentName].(string)
					parent = &value
				}

				if kind == "inference_trace" {
					return server.Store.RecentInferenceTraces(*parent, params.Args["limit"].(int), params.Args["offset"].(int))
				}
				fields := requestedResourceFields(params.Info, kind == "provider")
				if kind == "project" {
					if slices.Contains(fields, "operation") && !slices.Contains(fields, "id") {
						fields = append(fields, "id")
					}
					return server.Store.UserProjects(state(params.Context).user.ID, params.Args["limit"].(int), params.Args["offset"].(int), fields)
				}
				if kind == "agent" && slices.Contains(fields, "status") && !slices.Contains(fields, "id") {
					fields = append(fields, "id")
				}
				limit, offset := params.Args["limit"].(int), params.Args["offset"].(int)
				var rows []map[string]any
				var err error
				if scoped {
					owner, err := requestedResourceScope(params)
					if err != nil {
						return nil, err
					}
					rows, err = server.Store.ScopedResourceFields(kind, owner, false, limit, offset, fields)
					if err != nil {
						return nil, err
					}
				} else if kind == "agent" {
					rows, err = server.Store.UserConversations(state(params.Context).user.ID, *parent, limit, offset, fields, nil)
					server.applyLiveAgentStatus(rows...)
				} else {
					rows, err = server.Store.ListFields(kind, parent, limit, offset, fields)
				}
				if err == nil && kind == "message" {
					err = server.attachFileChanges(*parent, rows, params.Info)
				}

				if kind == "provider" {
					for _, row := range rows {
						modalModel, _ := row["modalModelId"].(string)
						if row["authMode"] == "oauth" || modalModel != "" {
							delete(row, "oauth")
							delete(row, "credential")
							continue
						}

						credential, _ := row["credential"].(string)
						oauth, _ := row["oauth"].(map[string]any)
						row["connected"] = row["catalogStatus"] == "ready" ||
							credential != "" ||
							oauth["accessToken"] != "" &&
								oauth["accessToken"] != nil

						row["accountLabel"] = oauth["accountLabel"]
						delete(row, "oauth")
						delete(row, "credential")
					}
				}

				return rows, err
			}),
		}
	}

	for _, kind := range []string{"project", "agent", "job"} {
		queries[kind] = &graphql.Field{
			Type: builder.output(resourceTypes[kind]),
			Args: graphql.FieldConfigArgument{
				"id": &graphql.ArgumentConfig{
					Type: graphql.NewNonNull(graphql.String),
				},
			},
			Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
				id := params.Args["id"].(string)
				if kind == "project" {
					project, _, err := server.visibleProject(state(params.Context).user, id)
					return project, err
				}
				var row map[string]any
				err := server.Store.Load(kind, id, &row)
				if kind == "agent" {
					server.applyLiveAgentStatus(row)
				}

				return row, err
			}),
		}
	}

	sshType := builder.sshKeyType()
	queries["sshKeys"] = &graphql.Field{
		Type: graphql.NewList(sshType),
		Args: scopedArgument(graphql.FieldConfigArgument{}),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			owner, err := requestedResourceScope(params)
			if err != nil {
				return nil, err
			}
			keys, err := server.Store.ListSSHKeysFor(owner)
			if err != nil {
				return nil, err
			}

			usages, err := server.Store.SSHKeyUsages()
			if err != nil {
				return nil, err
			}
			names, err := server.Store.SSHKeyNames()
			if err != nil {
				return nil, err
			}

			result := []any{}
			for _, key := range keys {
				pub, err := remote.PublicKey(key.X509Data)
				if err != nil {
					return nil, err
				}

				raw, err := remote.DecodePublicKey(pub)
				if err != nil {
					return nil, err
				}

				result = append(
					result,
					map[string]any{
						"id":          key.ID,
						"name":        names[key.ID],
						"publicKey":   pub,
						"fingerprint": remote.KeyFingerprint(raw),
						"purpose":     key.Purpose,
						"purposeId":   key.PurposeID,
						"usages":      mapList(usages[key.ID]),
						"canDelete":   len(usages[key.ID]) == 0,
						"canRevoke":   repositoryKeyCanRevoke(usages[key.ID]),
					},
				)
			}

			return result, nil
		}),
	}

	queries["trustedKeys"] = &graphql.Field{
		Type: graphql.NewList(sshType),
		Args: scopedArgument(graphql.FieldConfigArgument{}),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			owner, err := requestedResourceScope(params)
			if err != nil {
				return nil, err
			}
			keys, err := server.Store.TrustedKeysFor(owner)
			if err != nil {
				return nil, err
			}

			result := []any{}
			for _, raw := range keys {
				result = append(result, map[string]any{
					"publicKey":   hostPublic(raw),
					"fingerprint": remote.KeyFingerprint(raw),
				})
			}

			return result, nil
		}),
	}

	for name, field := range builder.providerQueries() {
		queries[name] = field
	}

	for name, field := range builder.gitQueries() {
		queries[name] = field
	}

	for name, field := range builder.huggingFaceQueries() {
		queries[name] = field
	}

	queries["conversation"] = builder.conversationField(queries)
	queries["conversationBootstrap"] = builder.conversationBootstrapField(queries)

	return queries
}

func sshKeyType() *graphql.Object {
	return graphql.NewObject(graphql.ObjectConfig{
		Name: "SSHKey",
		Fields: graphql.Fields{
			"id":        &graphql.Field{Type: graphql.Int},
			"name":      &graphql.Field{Type: graphql.String},
			"purpose":   &graphql.Field{Type: graphql.String},
			"purposeId": &graphql.Field{Type: graphql.String},
			"usages": &graphql.Field{
				Type: graphql.NewList(newSchemaBuilder(nil).output(reflect.TypeFor[datastore.SSHKeyUsage]())),
			},
			"canDelete":   &graphql.Field{Type: graphql.Boolean},
			"canRevoke":   &graphql.Field{Type: graphql.Boolean},
			"publicKey":   &graphql.Field{Type: graphql.String},
			"fingerprint": &graphql.Field{Type: graphql.String},
		},
	})
}

func repositoryKeyCanRevoke(usages []datastore.SSHKeyUsage) bool {
	if len(usages) == 0 {
		return false
	}

	for _, use := range usages {
		if use.Kind != "repository" || use.ProjectID != "" {
			return false
		}
	}

	return true
}
