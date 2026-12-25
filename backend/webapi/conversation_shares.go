package webapi

import (
	"reflect"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/auth"
)

type ConversationShare struct {
	Username   string `json:"username"`
	Name       string `json:"name"`
	Permission string `json:"permission"`
	Partial    bool   `json:"partial"`
}

func (builder *schemaBuilder) conversationShareFields(queries, mutations graphql.Fields) {
	server := builder.server
	mutations["archiveProject"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: gitStringArgs("projectId"),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			err := server.Engine.StartProjectMaintenance(params.Args["projectId"].(string), state(params.Context).user.ID, "archive", "", "")
			return err == nil, err
		}),
	}

	queries["conversationShares"] = &graphql.Field{
		Type: graphql.NewList(builder.output(reflect.TypeFor[ConversationShare]())),
		Args: gitStringArgs("agentId"),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			chat, owner := params.Args["agentId"].(string), state(params.Context).user.ID
			group, access, err := server.Store.AgentAccess(owner, chat, true)
			if err != nil || group == "" || access.Permission != "owner" {
				return nil, errProjectUnavailable
			}
			return server.Store.Recipients(chat, owner)
		}),
	}

	args := gitStringArgs("agentId", "username", "permission")
	args["related"] = &graphql.ArgumentConfig{Type: graphql.NewNonNull(graphql.Boolean)}
	mutations["setConversationShare"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: args,
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			username, err := auth.NormalizeUsername(params.Args["username"].(string))
			if err != nil {
				return false, err
			}
			err = server.Engine.ShareConversation(params.Args["agentId"].(string), state(params.Context).user.ID,
				username, params.Args["permission"].(string), params.Args["related"].(bool))
			return err == nil, err
		}),
	}
}
