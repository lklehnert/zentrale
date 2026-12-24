package webapi

import (
	"errors"
	"reflect"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

func (server *Server) requireProjectTargets(user domain.User, machines, pools []string) error {
	for kind, ids := range map[string][]string{"machine": machines, "pool": pools} {
		for _, id := range ids {
			if id == "" {
				continue
			}
			if !server.Engine.CanUseTarget(user, kind, id) {
				return errors.New("this machine or pool is not enabled for your account")
			}
		}
	}
	return nil
}

type ExecutionTarget struct {
	ID   string `json:"id"`
	Name string `json:"name"`
	Kind string `json:"kind"`
}

func (builder *schemaBuilder) executionTargets(conversation bool) *graphql.Field {
	server := builder.server
	return &graphql.Field{
		Type: graphql.NewList(builder.output(reflect.TypeFor[ExecutionTarget]())),
		Args: graphql.FieldConfigArgument{"globalOnly": {Type: graphql.Boolean}},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			user := state(params.Context).user
			rows, err := server.Store.TargetInventory(params.Context, user.ID)
			if err != nil {
				return nil, err
			}
			targets := make([]map[string]any, 0, len(rows))
			for _, row := range rows {
				if (params.Args["globalOnly"] == true && row.OwnerID != "") || !agent.HasTarget(user, row.OwnerID, row.Granted) {
					continue
				}
				if conversation {
					if row.Kind == "pool" {
						if !remote.ChatPoolAvailable(domain.Pool{ID: row.ID, OwnerID: row.OwnerID, Sandbox: row.Sandbox, Machines: row.Machines}) {
							continue
						}
					} else if _, err := remote.ChatMachineFor(row.Machine, user.ID); err != nil {
						continue
					}
				}
				targets = append(targets, map[string]any{"id": row.ID, "name": row.Name, "kind": row.Kind})
			}
			return targets, nil
		}),
	}
}

func (builder *schemaBuilder) targetGrantFields(queries, mutations graphql.Fields) {
	server := builder.server
	queries["conversationTargets"] = builder.executionTargets(true)
	queries["executionTargets"] = builder.executionTargets(false)
	grantList := graphql.NewList(graphql.NewNonNull(graphql.String))
	queries["targetGrants"] = &graphql.Field{
		Type: grantList, Args: gitStringArgs("userId"),
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			return server.Store.TargetGrants(params.Args["userId"].(string))
		}),
	}
	args := gitStringArgs("userId")
	args["targets"] = &graphql.ArgumentConfig{Type: graphql.NewNonNull(grantList)}
	mutations["setTargetGrants"] = &graphql.Field{
		Type: graphql.Boolean, Args: args,
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			userID := params.Args["userId"].(string)
			grants, err := convert[[]string](params.Args["targets"])
			if err != nil {
				return false, err
			}
			if err := server.Store.SaveTargetGrants(userID, grants); err != nil {
				return false, err
			}
			server.Engine.Emit("resources", "", nil)
			return true, nil
		}),
	}

	// Aliases for the original client share the same access checks.
	queries["projectTargets"] = queries["executionTargets"]
	queries["projectTargetGrants"] = queries["targetGrants"]
	mutations["setProjectTargetGrants"] = mutations["setTargetGrants"]
}
