package webapi

import (
	"encoding/json"
	"errors"
	"slices"
	"strings"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/domain"
)

func (server *Server) requireProjectTargets(user domain.User, machines, pools []string) error {
	grants, err := server.Engine.TargetGrants(user.ID)
	if err != nil {
		return err
	}
	for kind, ids := range map[string][]string{"machine": machines, "pool": pools} {
		for _, id := range ids {
			if id == "" {
				continue
			}
			var target struct {
				OwnerID      string `json:"ownerId"`
				JumpHostOnly bool   `json:"jumpHostOnly"`
			}
			if err := server.Store.LoadFields(kind, id, &target, []string{"ownerId", "jumpHostOnly"}); err != nil ||
				target.JumpHostOnly || !agent.HasTarget(user, grants, kind, id, target.OwnerID) {
				return errors.New("this machine or pool is not enabled for your account")
			}
		}
	}
	return nil
}

func (builder *schemaBuilder) projectTargetGrantFields(queries, mutations graphql.Fields) {
	server := builder.server
	grantList := graphql.NewList(graphql.NewNonNull(graphql.String))
	queries["projectTargetGrants"] = &graphql.Field{
		Type: grantList, Args: gitStringArgs("userId"),
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			return server.Engine.TargetGrants(params.Args["userId"].(string))
		}),
	}
	args := gitStringArgs("userId")
	args["targets"] = &graphql.ArgumentConfig{Type: graphql.NewNonNull(grantList)}
	mutations["setProjectTargetGrants"] = &graphql.Field{
		Type: graphql.Boolean, Args: args,
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			userID := params.Args["userId"].(string)
			if _, err := server.Store.UserAccount(userID); err != nil {
				return false, err
			}
			grants, err := convert[[]string](params.Args["targets"])
			if err != nil {
				return false, err
			}
			slices.Sort(grants)
			grants = slices.Compact(grants)
			for _, grant := range grants {
				kind, id, _ := strings.Cut(grant, ":")
				var target struct {
					JumpHostOnly bool   `json:"jumpHostOnly"`
					OwnerID      string `json:"ownerId"`
				}
				if (kind != "machine" && kind != "pool") || id == "" ||
					server.Store.Load(kind, id, &target) != nil || target.JumpHostOnly || target.OwnerID != "" {
					return false, errors.New("unknown project machine or pool")
				}
			}
			encoded, err := json.Marshal(grants)
			if err != nil {
				return false, err
			}
			if err := server.Store.SetSetting("project_targets:"+userID, string(encoded)); err != nil {
				return false, err
			}
			server.Engine.Emit("resources", "", nil)
			return true, nil
		}),
	}
}
