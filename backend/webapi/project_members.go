package webapi

import (
	"errors"
	"reflect"
	"slices"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/auth"
	"github.com/lklehnert/zentrale/domain"
)

type ProjectMember struct {
	Username string `json:"username"`
	Name     string `json:"name"`
	ReadOnly bool   `json:"readOnly"`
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
			var project domain.Project
			if err := server.Store.Load("project", params.Args["projectId"].(string), &project); err != nil ||
				project.Owner() != state(params.Context).user.ID {
				return nil, errProjectUnavailable
			}

			members := make([]ProjectMember, 0, len(project.MemberIDs))
			for _, id := range project.MemberIDs {
				account, err := server.Store.UserAccount(id)
				if err != nil {
					return nil, err
				}
				members = append(members, ProjectMember{Username: account.Username, Name: account.Name, ReadOnly: slices.Contains(project.ReadOnlyMemberIDs, id)})
			}
			return mapList(members), nil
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
