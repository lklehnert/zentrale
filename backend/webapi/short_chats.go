package webapi

import (
	"context"
	"errors"
	"reflect"
	"strings"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/gitforge"
)

func (builder *schemaBuilder) shortChatFields(queries, mutations graphql.Fields) {
	server := builder.server
	chatType := builder.output(reflect.TypeFor[domain.Agent]())
	mutations["setConversationVPN"] = &graphql.Field{Type: graphql.Boolean, Args: graphql.FieldConfigArgument{
		"id": {Type: graphql.NewNonNull(graphql.String)}, "required": {Type: graphql.NewNonNull(graphql.Boolean)},
	}, Resolve: authenticated(func(p graphql.ResolveParams) (any, error) {
		err := server.Engine.SetConversationVPN(state(p.Context).user.ID, p.Args["id"].(string), p.Args["required"].(bool))
		return err == nil, err
	})}
	mutations["setConversationTarget"] = &graphql.Field{Type: graphql.Boolean, Args: gitStringArgs("id", "target"), Resolve: authenticated(func(p graphql.ResolveParams) (any, error) {
		err := server.Engine.SetConversationTarget(state(p.Context).user.ID, p.Args["id"].(string), p.Args["target"].(string))
		return err == nil, err
	})}
	sourceArgs := gitStringArgs("id", "url")
	for _, name := range []string{"remove", "writable"} {
		sourceArgs[name] = &graphql.ArgumentConfig{Type: graphql.Boolean, DefaultValue: false}
	}
	mutations["setConversationRepository"] = &graphql.Field{Type: graphql.Boolean, Args: sourceArgs, Resolve: authenticated(func(p graphql.ResolveParams) (any, error) {
		remove, _ := p.Args["remove"].(bool)
		writable, _ := p.Args["writable"].(bool)
		err := server.Engine.SetConversationRepository(state(p.Context).user.ID, p.Args["id"].(string), p.Args["url"].(string), remove, writable)
		return err == nil, err
	})}
	queries["shortChatSettings"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[agent.ShortChatSettings]()),
		Resolve: adminOnly(func(_ graphql.ResolveParams) (any, error) {
			settings, err := server.Engine.ShortChatSettings()
			return mapOf(settings), err
		}),
	}

	saveSettings := resourceMutation(builder, func(_ context.Context, settings agent.ShortChatSettings) (agent.ShortChatSettings, error) {
		return server.Engine.SaveShortChatSettings(settings)
	})
	saveSettings.Resolve = adminOnly(saveSettings.Resolve)
	mutations["saveShortChatSettings"] = saveSettings
	privateSettings := reflect.TypeFor[agent.PrivateChatSettings]()
	queries["privateChatSettings"] = &graphql.Field{Type: builder.output(privateSettings), Resolve: adminOnly(func(p graphql.ResolveParams) (any, error) {
		current, err := server.Engine.PrivateChatSettings()
		return server.modelSettings(p.Context, current, current.Model, err)
	})}
	mutations["savePrivateChatSettings"] = &graphql.Field{Type: builder.output(privateSettings), Args: graphql.FieldConfigArgument{
		"input": {Type: graphql.NewNonNull(builder.input(privateSettings))}, "searchKey": {Type: graphql.String},
	}, Resolve: adminOnly(func(p graphql.ResolveParams) (any, error) {
		settings, err := convert[agent.PrivateChatSettings](p.Args["input"])
		if err != nil {
			return nil, err
		}
		key, _ := p.Args["searchKey"].(string)
		saved, err := server.Engine.SavePrivateChatSettings(settings, key)
		return server.modelSettings(p.Context, saved, saved.Model, err)
	})}
	builder.shortChatKnowledgeFields(queries, mutations)
	builder.shortChatMemoryFields(queries, mutations)
	builder.shortChatEmailFields(queries, mutations)
	queries["shortChat"] = &graphql.Field{
		Type: chatType,
		Args: gitStringArgs("id"),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			id := params.Args["id"].(string)
			chat, err := server.Store.OwnedChat(state(params.Context).user.ID, id)
			if err != nil {
				return nil, errProjectUnavailable
			}

			row := mapOf(chat)
			server.applyLiveAgentStatus(row)
			return row, nil
		}),
	}
	queries["shortChats"] = &graphql.Field{
		Type: graphql.NewList(chatType),
		Args: graphql.FieldConfigArgument{
			"limit":  {Type: graphql.Int, DefaultValue: 100},
			"offset": {Type: graphql.Int, DefaultValue: 0},
			"pinned": {Type: graphql.Boolean},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			var pinned *bool
			if value, ok := params.Args["pinned"].(bool); ok {
				pinned = &value
			}

			return server.Store.ShortChats(state(params.Context).user.ID, params.Args["limit"].(int),
				params.Args["offset"].(int), requestedResourceFields(params.Info, false), pinned)
		}),
	}
	mutations["setShortChatPinned"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: graphql.FieldConfigArgument{
			"id":     {Type: graphql.NewNonNull(graphql.String)},
			"pinned": {Type: graphql.NewNonNull(graphql.Boolean)},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			err := server.Engine.SetShortChatPinned(state(params.Context).user.ID,
				params.Args["id"].(string), params.Args["pinned"].(bool))
			return err == nil, err
		}),
	}
	mutations["createConversation"] = &graphql.Field{
		Type: chatType,
		Args: graphql.FieldConfigArgument{
			"workspaceId":      {Type: graphql.String, DefaultValue: ""},
			"githubUrl":        {Type: graphql.String, DefaultValue: ""},
			"separateWorktree": {Type: graphql.Boolean, DefaultValue: false},
			"name":             {Type: graphql.String, DefaultValue: ""},
			"choice":           {Type: builder.input(reflect.TypeFor[domain.ModelChoice]())},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			choice, err := convert[domain.ModelChoice](params.Args["choice"])
			if err != nil {
				return nil, err
			}

			user := state(params.Context).user
			opts := agent.ConversationOptions{Choice: choice}
			opts.Name, _ = params.Args["name"].(string)
			opts.WorkspaceID, _ = params.Args["workspaceId"].(string)
			opts.SeparateWorktree, _ = params.Args["separateWorktree"].(bool)
			if opts.WorkspaceID != "" {
				if err := server.projectAccess(user, opts.WorkspaceID, true, false); err != nil {
					return nil, err
				}
			}
			if err := server.requireSelectableModel(user, opts.WorkspaceID, choice); err != nil {
				return nil, err
			}
			if raw, _ := params.Args["githubUrl"].(string); strings.TrimSpace(raw) != "" {
				source, err := gitforge.FetchGitHubTaskSource(params.Context, raw)
				if err != nil {
					return nil, err
				}
				opts.Sources = []domain.TaskSource{source}
			}
			chat, err := server.Engine.CreateConversation(user.ID, opts)
			return mapOf(chat), err
		}),
	}

	shareConfig := reflect.TypeFor[agent.FileShareConfig]()
	queries["fileShares"] = &graphql.Field{
		Type: graphql.NewList(builder.output(shareConfig)),
		Resolve: adminOnly(func(_ graphql.ResolveParams) (any, error) {
			return server.Engine.FileShares()
		}),
	}
	mutations["saveFileShare"] = &graphql.Field{
		Type: builder.output(shareConfig),
		Args: graphql.FieldConfigArgument{
			"input":    {Type: graphql.NewNonNull(builder.input(shareConfig))},
			"password": {Type: graphql.String},
		},
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			config, password, err := fileShareInput(params)
			if err != nil {
				return nil, err
			}

			saved, err := server.Engine.SaveFileShare(config, password)
			return mapOf(saved), err
		}),
	}
	mutations["checkFileShare"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[agent.FileShareCheck]()),
		Args: graphql.FieldConfigArgument{
			"input":    {Type: graphql.NewNonNull(builder.input(shareConfig))},
			"password": {Type: graphql.String},
			"userId":   {Type: graphql.String},
		},
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			config, password, err := fileShareInput(params)
			if err != nil {
				return nil, err
			}

			userID, _ := params.Args["userId"].(string)
			if userID == "" {
				userID = state(params.Context).user.ID
			}
			checked, err := server.Engine.CheckFileShare(params.Context, config, password, userID)
			return mapOf(checked), err
		}),
	}
	mutations["deleteFileShare"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: gitStringArgs("id"),
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			err := server.Engine.DeleteFileShare(params.Args["id"].(string))
			return err == nil, err
		}),
	}
}

func fileShareInput(params graphql.ResolveParams) (agent.FileShareConfig, *string, error) {
	config, err := convert[agent.FileShareConfig](params.Args["input"])
	var password *string
	if value, ok := params.Args["password"].(string); ok {
		password = &value
	}
	return config, password, err
}

func (server *Server) deleteAccess(user domain.User, kind, id string) error {
	switch kind {
	case "agent":
		return server.agentAccess(user, id, true)
	case "project":
		return server.projectAccess(user, id, true, true)
	case "source":
		var source domain.Source
		if err := server.Store.Load(kind, id, &source); err != nil {
			return errProjectUnavailable
		}
		return server.projectAccess(user, source.ProjectID, true, true)
	case "machine", "provider":
		return server.manageScopedResource(user, kind, id)
	default:
		return errors.New("unsupported deletion")
	}
}
