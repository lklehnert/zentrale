package webapi

import (
	"errors"
	"reflect"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/auth"
)

type ProjectMember struct {
	Username string `json:"username"`
	Name     string `json:"name"`
	ReadOnly bool   `json:"readOnly"`
	Partial  bool   `json:"partial"`
}

func (builder *schemaBuilder) projectMemberFields(queries, mutations graphql.Fields) {
	server := builder.server
	mutations["archiveProject"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: gitStringArgs("projectId"),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			err := server.Engine.StartProjectMaintenance(params.Args["projectId"].(string), state(params.Context).user.ID, "archive", "", "")
			return err == nil, err
		}),
	}

	queries["projectMembers"] = &graphql.Field{
		Type: graphql.NewList(builder.output(reflect.TypeFor[ProjectMember]())),
		Args: gitStringArgs("projectId"),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			id, user := params.Args["projectId"].(string), state(params.Context).user
			if err := server.projectAccess(user, id, false, true); err != nil {
				return nil, errProjectUnavailable
			}
			return server.Store.Recipients(id, user.ID)
		}),
	}

	args := gitStringArgs("projectId", "username")
	args["add"] = &graphql.ArgumentConfig{Type: graphql.NewNonNull(graphql.Boolean)}
	args["readOnly"] = &graphql.ArgumentConfig{Type: graphql.Boolean, DefaultValue: false}
	mutations["setProjectMember"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: args,
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			user, id := state(params.Context).user, params.Args["projectId"].(string)
			if err := server.projectAccess(user, id, true, true); err != nil {
				return false, err
			}

			username, err := auth.NormalizeUsername(params.Args["username"].(string))
			if err != nil {
				return false, err
			}
			account, err := server.Store.AccountByUsername(username)
			if err != nil {
				return false, errors.New("user not found")
			}
			readOnly, _ := params.Args["readOnly"].(bool)
			err = server.Engine.SetProjectMemberAccess(id, user.ID, account.ID, params.Args["add"].(bool), readOnly)
			return err == nil, err
		}),
	}
}
