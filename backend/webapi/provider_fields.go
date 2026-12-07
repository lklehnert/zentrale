package webapi

import (
	"database/sql"
	"errors"
	"reflect"
	"strings"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providerlogin"
)

func (builder *schemaBuilder) providerQueries() graphql.Fields {
	server := builder.server
	queries := graphql.Fields{}
	queries["modelPolicy"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[agent.ModelPolicy]()),
		Args: gitStringArgs("providerId"),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			policy, err := server.Engine.ModelPolicy(params.Args["providerId"].(string))
			return mapOf(policy), err
		}),
	}
	queries["modelProviders"] = &graphql.Field{
		Type: graphql.NewList(builder.output(reflect.TypeFor[ModelProvider]())),
		Args: graphql.FieldConfigArgument{
			"projectId":       {Type: graphql.String, DefaultValue: ""},
			"includePersonal": {Type: graphql.Boolean, DefaultValue: false},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			user := state(params.Context).user
			projectID, _ := params.Args["projectId"].(string)
			owner := ""
			if params.Args["includePersonal"] == true || projectID != "" {
				var err error
				owner, err = server.modelCatalogOwner(user, projectID)
				if err != nil {
					return nil, err
				}
			}
			providers, err := server.Store.ScopedResourceFields("provider", owner, true, 500, 0, []string{
				"id", "name", "connected", "modelCount", "authMode", "catalogStatus", "ownerId",
			})
			if err != nil {
				return nil, err
			}
			result := make([]ModelProvider, 0, len(providers))
			for _, provider := range providers {
				id, _ := provider["id"].(string)
				name, _ := provider["name"].(string)
				count, _ := provider["modelCount"].(float64)
				ready := provider["connected"] == true ||
					(provider["authMode"] != "oauth" && provider["catalogStatus"] == "ready")
				if ready && count > 0 {
					personal, _ := provider["ownerId"].(string)
					if personal != "" && personal != user.ID {
						found, err := server.Store.ProjectHasModel(projectID, id, "")
						if err != nil {
							return nil, err
						}
						if !found {
							continue
						}
					}
					result = append(result, ModelProvider{ID: id, Name: name, Personal: personal != ""})
				}
			}
			return mapList(result), nil
		}),
	}
	queries["providerLogin"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.ProviderLogin]()),
		Args: gitStringArgs("id"),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			value, err := server.Engine.ProviderLogin(params.Args["id"].(string))
			if err != nil || value == nil {
				return nil, err
			}
			if err := server.manageScopedResource(state(params.Context).user, "provider", value.ProviderID); err != nil {
				return nil, err
			}
			return mapOf(*value), nil
		}),
	}
	queries["usageSummary"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.UsageSummary]()),
		Args: graphql.FieldConfigArgument{"agentId": {Type: graphql.NewNonNull(graphql.String)}},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			summary, err := server.Store.UsageSummary(params.Args["agentId"].(string))
			return mapOf(summary), err
		}),
	}

	queries["recentMessages"] = &graphql.Field{
		Type: graphql.NewList(builder.output(reflect.TypeFor[domain.Message]())),
		Args: graphql.FieldConfigArgument{
			"agentId":  {Type: graphql.NewNonNull(graphql.String)},
			"beforeId": {Type: graphql.String, DefaultValue: ""},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			agentID := params.Args["agentId"].(string)
			rows, err := server.Store.TranscriptBeforeFields(agentID, 100, params.Args["beforeId"].(string), requestedResourceFields(params.Info, false))
			if err == nil {
				err = server.attachFileChanges(agentID, rows, params.Info)
			}

			return rows, err
		}),
	}

	queries["model"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.LanguageModel]()),
		Args: graphql.FieldConfigArgument{
			"providerId": {Type: graphql.NewNonNull(graphql.String)},
			"modelId":    {Type: graphql.NewNonNull(graphql.String)},
			"projectId":  {Type: graphql.String, DefaultValue: ""},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			provider, err := server.modelCatalogProvider(params)
			if err != nil {
				return nil, err
			}
			var model map[string]any
			err = server.Store.Load("model", provider.ID+":"+params.Args["modelId"].(string), &model)
			if errors.Is(err, sql.ErrNoRows) {
				return nil, nil
			}
			if err == nil {
				if levels, ok := model["reasoningLevels"].([]any); !ok || len(levels) == 0 {
					model["reasoningLevels"] = domain.ReasoningLevels(provider.Kind, params.Args["modelId"].(string))
				}
			}

			return model, err
		}),
	}

	queries["modelDefaults"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.ModelDefaults]()),
		Args: graphql.FieldConfigArgument{"projectId": {Type: graphql.String}},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			user := state(params.Context).user
			if id, _ := params.Args["projectId"].(string); id != "" {
				var project domain.Project
				if err := server.Store.LoadFields("project", id, &project, []string{"ownerId", "memberIds"}); err != nil || !canSeeProject(user, project) {
					return nil, errProjectUnavailable
				}
				defaults, err := server.Engine.EffectiveProjectModelDefaults(project.Owner(), user.ID)
				return mapOf(defaults), err
			}
			defaults, err := server.Engine.EffectiveModelDefaults(agent.ProjectModels, user.ID)
			return mapOf(defaults), err
		}),
	}
	queries["humanizerSettings"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.HumanizerSettings]()),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			settings, err := server.Engine.HumanizerSettings()
			return mapOf(settings), err
		}),
	}
	queries["policyHandoverSettings"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.PolicyHandoverSettings]()),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			settings, err := server.Engine.PolicyHandoverSettings()
			return mapOf(settings), err
		}),
	}
	queries["conversationModels"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.ModelDefaults]()),
		Args: gitStringArgs("agentId"),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			choices, err := server.Engine.ConversationModels(params.Args["agentId"].(string))
			return mapOf(choices), err
		}),
	}

	queries["models"] = &graphql.Field{
		Type: graphql.NewList(graphql.NewNonNull(builder.output(reflect.TypeFor[domain.LanguageModel]()))),
		Args: graphql.FieldConfigArgument{
			"providerId": {Type: graphql.NewNonNull(graphql.String)},
			"projectId":  {Type: graphql.String, DefaultValue: ""},
			"search":     {Type: graphql.String, DefaultValue: ""},
			"limit":      {Type: graphql.Int, DefaultValue: 100},
			"offset":     {Type: graphql.Int, DefaultValue: 0},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			provider, err := server.modelCatalogProvider(params)
			if err != nil {
				return nil, err
			}
			projectID := ""
			if provider.OwnerID != "" && provider.OwnerID != state(params.Context).user.ID {
				projectID, _ = params.Args["projectId"].(string)
			}
			models, err := server.Store.SearchProjectModels(
				provider.ID, projectID, params.Args["search"].(string),
				params.Args["limit"].(int), params.Args["offset"].(int),
			)
			if err != nil {
				return nil, err
			}
			for _, model := range models {
				if levels, ok := model["reasoningLevels"].([]any); !ok || len(levels) == 0 {
					model["reasoningLevels"] = domain.ReasoningLevels(provider.Kind, model["id"].(string))
				}
			}
			return models, nil
		}),
	}

	methodType := graphql.NewObject(graphql.ObjectConfig{
		Name: "ProviderKind",
		Fields: graphql.Fields{
			"id":          {Type: graphql.NewNonNull(graphql.String)},
			"name":        {Type: graphql.NewNonNull(graphql.String)},
			"authMethods": {Type: graphql.NewNonNull(graphql.NewList(graphql.NewNonNull(graphql.String)))},
		},
	})

	queries["providerKinds"] = &graphql.Field{
		Type: graphql.NewList(methodType),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			kinds := []any{}
			for _, entry := range []struct{ id, name string }{
				{"openai", "OpenAI"},
				{"anthropic", "Anthropic"},
				{"openrouter", "OpenRouter"},
				{"commandcode", "Command Code MOAT"},
				{"featherless", "Featherless"},
				{"modal", "Modal"},
				{"replicate", "Replicate"},
				{"fal", "fal.ai"},

				{
					"opencode",
					"OpenCode",
				},
				{
					"mistral",
					"Mistral",
				},
				{
					"litellm",
					"LiteLLM",
				},
				{
					"gemini",
					"Google / Gemini",
				},
			} {
				kinds = append(
					kinds,
					map[string]any{
						"id":          entry.id,
						"name":        entry.name,
						"authMethods": providerlogin.SupportedMethods(entry.id),
					},
				)
			}

			return kinds, nil
		}),
	}

	return queries
}

type ModelProvider struct {
	ID       string `json:"id"`
	Name     string `json:"name"`
	Personal bool   `json:"personal"`
}

func (builder *schemaBuilder) providerMutations() graphql.Fields {
	server := builder.server
	mutations := graphql.Fields{}
	mutations["saveModelPolicy"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[agent.ModelPolicy]()),
		Args: graphql.FieldConfigArgument{
			"providerId": {Type: graphql.NewNonNull(graphql.String)},
			"input":      {Type: graphql.NewNonNull(builder.input(reflect.TypeFor[agent.ModelPolicy]()))},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			policy, err := convert[agent.ModelPolicy](params.Args["input"])
			if err != nil {
				return nil, err
			}
			policy, err = server.Engine.SaveModelPolicy(params.Args["providerId"].(string), policy)
			return mapOf(policy), err
		}),
	}
	mutations["saveModelMetadata"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: graphql.FieldConfigArgument{
			"providerId": {Type: graphql.NewNonNull(graphql.String)},
			"modelId":    {Type: graphql.NewNonNull(graphql.String)},
			"input":      {Type: graphql.NewNonNull(builder.input(reflect.TypeFor[domain.ModelMetadata]()))},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			metadata, err := convert[domain.ModelMetadata](params.Args["input"])
			if err != nil {
				return false, err
			}

			return true, server.Engine.SaveModelMetadata(params.Args["providerId"].(string), params.Args["modelId"].(string), metadata)
		}),
	}

	choiceInput := builder.input(reflect.TypeFor[domain.ModelChoice]())
	requiredString := func(name string) graphql.FieldConfigArgument {
		return graphql.FieldConfigArgument{name: {Type: graphql.NewNonNull(graphql.String)}}
	}
	mutations["setupModalHumanizer"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.Provider]()),
		Args: scopedArgument(graphql.FieldConfigArgument{
			"tokenId":     {Type: graphql.String, DefaultValue: ""},
			"tokenSecret": {Type: graphql.String, DefaultValue: ""},
			"modelId":     {Type: graphql.String, DefaultValue: ""},
		}),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			owner, err := requestedResourceScope(params)
			if err != nil {
				return nil, err
			}
			provider, err := server.Engine.SetupModalHumanizerFor(owner, params.Args["tokenId"].(string), params.Args["tokenSecret"].(string), params.Args["modelId"].(string))
			return mapOf(provider), err
		}),
	}
	mutations["setConversationModel"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: graphql.FieldConfigArgument{
			"agentId": {Type: graphql.NewNonNull(graphql.String)},
			"role":    {Type: graphql.NewNonNull(graphql.String)},
			"choice":  {Type: graphql.NewNonNull(choiceInput)},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			choice, err := convert[domain.ModelChoice](params.Args["choice"])
			if err != nil {
				return false, err
			}
			id := params.Args["agentId"].(string)
			var record domain.Agent
			if err := server.Store.Load("agent", id, &record); err != nil {
				return false, err
			}
			scope := agent.ProjectModels
			if record.ChatOwnerID != "" {
				scope = agent.ChatModels
			}
			if err := server.requireSelectableModel(scope, state(params.Context).user, record.ProjectID, choice); err != nil {
				return false, err
			}
			err = server.Engine.SetConversationModel(id, params.Args["role"].(string), choice)
			return err == nil, err
		}),
	}

	mutations["setModelDefaults"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: graphql.FieldConfigArgument{
			"input": {
				Type: graphql.NewNonNull(builder.input(reflect.TypeFor[domain.ModelDefaults]())),
			},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			defaults, err := convert[domain.ModelDefaults](params.Args["input"])
			if err != nil {
				return false, err
			}

			return true, server.Engine.SaveModelDefaults(defaults)
		}),
	}
	mutations["setHumanizer"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: graphql.FieldConfigArgument{
			"input": {Type: graphql.NewNonNull(builder.input(reflect.TypeFor[domain.HumanizerSettings]()))},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			settings, err := convert[domain.HumanizerSettings](params.Args["input"])
			if err != nil {
				return false, err
			}
			err = server.Engine.SaveHumanizer(settings)
			return err == nil, err
		}),
	}
	mutations["setPolicyHandover"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: graphql.FieldConfigArgument{
			"input": {Type: graphql.NewNonNull(builder.input(reflect.TypeFor[domain.PolicyHandoverSettings]()))},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			settings, err := convert[domain.PolicyHandoverSettings](params.Args["input"])
			if err != nil {
				return false, err
			}
			err = server.Engine.SavePolicyHandover(settings)
			return err == nil, err
		}),
	}

	mutations["refreshModels"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: requiredString("providerId"),

		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			return true, server.Engine.RefreshProviderModels(params.Context, params.Args["providerId"].(string))
		}),
	}

	mutations["beginProviderLogin"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.ProviderLogin]()),
		Args: graphql.FieldConfigArgument{
			"providerId":  {Type: graphql.NewNonNull(graphql.String)},
			"redirectUri": {Type: graphql.String, DefaultValue: ""},
		},

		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			ctx, err := browserLoginContext(params.Context, params.Args["redirectUri"].(string))
			if err != nil {
				return nil, err
			}

			login, err := server.Engine.BeginProviderLogin(ctx, params.Args["providerId"].(string))
			return mapOf(login), err
		}),
	}

	mutations["pollProviderLogin"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.ProviderLogin]()),
		Args: graphql.FieldConfigArgument{
			"id":   {Type: graphql.NewNonNull(graphql.String)},
			"code": {Type: graphql.String, DefaultValue: ""},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			login, err := server.Engine.PollProviderLogin(params.Context, params.Args["id"].(string), params.Args["code"].(string))
			return mapOf(login), err
		}),
	}

	mutations["cancelProviderLogin"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: requiredString("id"),

		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			return true, server.Engine.CancelProviderLogin(params.Args["id"].(string))
		}),
	}

	mutations["disconnectProvider"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: requiredString("providerId"),

		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			return true, server.Engine.DisconnectProvider(params.Args["providerId"].(string))
		}),
	}

	mutations["createAgent"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.Agent]()),
		Args: graphql.FieldConfigArgument{
			"projectId": {Type: graphql.NewNonNull(graphql.String)},

			"name": {Type: graphql.NewNonNull(graphql.String)},

			"main":             {Type: choiceInput},
			"approver":         {Type: choiceInput},
			"githubUrl":        {Type: graphql.String},
			"separateWorktree": {Type: graphql.Boolean},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			mainChoice, err := convert[domain.ModelChoice](params.Args["main"])
			if err != nil {
				return nil, err
			}

			approverChoice, err := convert[domain.ModelChoice](params.Args["approver"])
			if err != nil {
				return nil, err
			}
			if err := server.requireSelectableModel(agent.ProjectModels, state(params.Context).user, params.Args["projectId"].(string), mainChoice, approverChoice); err != nil {
				return nil, err
			}

			separateWorktree, _ := params.Args["separateWorktree"].(bool)
			options := agent.ProjectTaskOptions{SeparateWorktree: separateWorktree}
			if raw, _ := params.Args["githubUrl"].(string); strings.TrimSpace(raw) != "" {
				source, err := fetchGitHubTaskSource(params.Context, githubTaskClient, raw)
				if err != nil {
					return nil, err
				}
				options.TaskSources = []domain.TaskSource{source}
			}

			created, err := server.Engine.CreateProjectTaskFor(
				state(params.Context).user.ID, params.Args["projectId"].(string),
				params.Args["name"].(string), mainChoice, approverChoice, options,
			)

			return mapOf(created), err
		}),
	}

	mutations["testProvider"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: graphql.FieldConfigArgument{
			"providerId": {Type: graphql.NewNonNull(graphql.String)},
			"modelId":    {Type: graphql.NewNonNull(graphql.String)},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			return server.Engine.TestProvider(params.Context, params.Args["providerId"].(string), params.Args["modelId"].(string))
		}),
	}

	return mutations
}
