package webapi

import (
	"context"
	"database/sql"
	"errors"
	"reflect"
	"slices"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/domain"
)

// Resolve all metadata in a policy from the same SQLite snapshot, including
// the two defaults. Authorization runs in the parent resolver.
func (s *Server) modelPolicy(ctx context.Context, policy agent.ModelPresetPolicy, err error) (map[string]any, error) {
	if err != nil {
		return nil, err
	}
	choices := append(slices.Clone(policy.Presets), policy.Defaults.Main, policy.Defaults.Approver)
	rows, err := s.Store.DescribeModels(ctx, choices)
	if err != nil {
		return nil, err
	}
	n := len(policy.Presets)
	return map[string]any{"configured": policy.Configured, "presets": rows[:n],
		"defaults": map[string]any{"main": rows[n], "approver": rows[n+1]}}, nil
}

func (s *Server) modelDefaults(ctx context.Context, defaults domain.ModelDefaults, err error) (any, error) {
	data, err := s.modelPolicy(ctx, agent.ModelPresetPolicy{Defaults: defaults}, err)
	return data["defaults"], err
}

func (s *Server) modelSettings(ctx context.Context, settings any, choice domain.ModelChoice, err error) (any, error) {
	if err != nil {
		return nil, err
	}
	out := mapOf(settings)
	if choice.ModelID != "" {
		rows, err := s.Store.DescribeModels(ctx, []domain.ModelChoice{choice})
		if err != nil {
			return nil, err
		}
		out["model"] = rows[0]
	}
	return out, nil
}

func (builder *schemaBuilder) selectedModelContextWindow(params graphql.ResolveParams) (any, error) {
	source, _ := params.Source.(map[string]any)
	providerID, _ := source["providerId"].(string)
	modelID, _ := source["modelId"].(string)
	owner, _ := source["chatOwnerId"].(string)
	if providerID == "" && modelID == "" && owner != "" {
		defaults, err := builder.server.Engine.EffectiveModelDefaults(agent.ChatModels, owner)
		if err != nil {
			return nil, err
		}
		choice := defaults.Main
		if source["role"] == "approver" {
			choice = defaults.Approver
		}
		providerID, modelID = choice.ProviderID, choice.ModelID
	}
	if providerID == "" || modelID == "" {
		return nil, nil
	}

	var model domain.LanguageModel
	if err := builder.server.Store.LoadFields("model", providerID+":"+modelID, &model, []string{"contextWindow"}); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return nil, nil
		}
		return nil, err
	}
	if model.ContextWindow <= 0 {
		return nil, nil
	}

	return model.ContextWindow, nil
}

func (server *Server) selectableModelPresets(scope string, user domain.User) ([]domain.ModelChoice, error) {
	policy, err := server.Engine.ModelPresetPolicy(scope)
	if err != nil || policy.Configured {
		return policy.Presets, err
	}
	if user.IsAdmin() {
		return nil, nil // Keep the legacy catalog accessible to admins during setup.
	}

	presets := []domain.ModelChoice{}
	for _, choice := range []domain.ModelChoice{policy.Defaults.Main, policy.Defaults.Approver} {
		if choice.ModelID != "" && !agent.Released(presets, choice) {
			presets = append(presets, choice)
		}
	}
	return presets, nil
}

func (server *Server) requireSelectableModel(scope string, user domain.User, projectID string, choices ...domain.ModelChoice) error {
	presets, err := server.selectableModelPresets(scope, user)
	if err != nil {
		return err
	}
	owner, err := server.modelCatalogOwner(user, projectID)
	if err != nil {
		return err
	}
	for _, choice := range choices {
		if choice == (domain.ModelChoice{}) {
			continue
		}
		var provider domain.Provider
		if err := server.Store.LoadFields("provider", choice.ProviderID, &provider, []string{"ownerId"}); err != nil {
			return errResourceUnavailable
		}
		if provider.OwnerID != "" {
			if provider.OwnerID != owner {
				return errResourceUnavailable
			}
			if provider.OwnerID != user.ID {
				if err := server.requireProjectModel(projectID, choice.ProviderID, choice.ModelID); err != nil {
					return err
				}
			}
			continue
		}
		if presets != nil && !agent.Released(presets, choice) {
			return errors.New("select a released model")
		}
	}
	return nil
}

func (builder *schemaBuilder) modelPresetFields(queries, mutations graphql.Fields) {
	server := builder.server
	policyType := reflect.TypeFor[agent.ModelPresetPolicy]()
	defaultsType := reflect.TypeFor[domain.ModelDefaults]()
	choiceType := reflect.TypeFor[domain.ModelChoice]()
	queries["shortChatModelOptions"] = &graphql.Field{
		Type: builder.output(policyType),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			user := state(params.Context).user
			presets, err := server.selectableModelPresets(agent.ChatModels, user)
			if err != nil {
				return nil, err
			}

			defaults, err := server.Engine.EffectiveModelDefaults(agent.ChatModels, user.ID)
			if defaults.Main.ModelID != "" && !agent.Released(presets, defaults.Main) {
				presets = append([]domain.ModelChoice{defaults.Main}, presets...)
			}
			return server.modelPolicy(params.Context, agent.ModelPresetPolicy{Presets: presets, Defaults: defaults}, err)
		}),
	}
	queries["modelPresetPolicy"] = &graphql.Field{
		Type: builder.output(policyType), Args: gitStringArgs("scope"),
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			policy, err := server.Engine.ModelPresetPolicy(params.Args["scope"].(string))
			return server.modelPolicy(params.Context, policy, err)
		}),
	}
	queries["personalModelDefaults"] = &graphql.Field{
		Type: builder.output(defaultsType), Args: gitStringArgs("scope"),
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			defaults, err := server.Engine.PersonalModelDefaults(params.Args["scope"].(string), state(params.Context).user.ID)
			return server.modelDefaults(params.Context, defaults, err)
		}),
	}
	queries["conversationModelPresets"] = &graphql.Field{
		Type: graphql.NewList(builder.output(choiceType)), Args: gitStringArgs("agentId"),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			id := params.Args["agentId"].(string)
			if err := server.agentAccess(state(params.Context).user, id, false); err != nil {
				return nil, err
			}
			var record domain.Agent
			if err := server.Store.Load("agent", id, &record); err != nil {
				return nil, err
			}
			scope := agent.ProjectModels
			if record.ChatOwnerID != "" {
				scope = agent.ChatModels
			}
			presets, err := server.selectableModelPresets(scope, state(params.Context).user)
			if err != nil || presets == nil {
				return nil, err
			}
			return server.Store.DescribeModels(params.Context, presets)
		}),
	}

	mutations["setModelRelease"] = &graphql.Field{Type: graphql.Boolean,
		Args: graphql.FieldConfigArgument{"choice": {Type: graphql.NewNonNull(builder.input(choiceType))}, "enabled": {Type: graphql.NewNonNull(graphql.Boolean)}, "default": {Type: graphql.NewNonNull(graphql.Boolean)}},
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			choice, err := convert[domain.ModelChoice](params.Args["choice"])
			if err != nil {
				return false, err
			}
			err = server.Engine.SetModelRelease(choice, params.Args["enabled"].(bool), params.Args["default"].(bool))
			return err == nil, err
		}),
	}
	mutations["setModelPresetPolicy"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: graphql.FieldConfigArgument{
			"scope":    {Type: graphql.NewNonNull(graphql.String)},
			"presets":  {Type: graphql.NewNonNull(graphql.NewList(graphql.NewNonNull(builder.input(choiceType))))},
			"defaults": {Type: graphql.NewNonNull(builder.input(defaultsType))},
		},
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			defaults, err := convert[domain.ModelDefaults](params.Args["defaults"])
			if err != nil {
				return false, err
			}
			presets, err := convert[[]domain.ModelChoice](params.Args["presets"])
			if err != nil {
				return false, err
			}
			err = server.Engine.SaveModelPresetPolicy(params.Args["scope"].(string), agent.ModelPresetPolicy{Presets: presets, Defaults: defaults})
			return err == nil, err
		}),
	}
	mutations["setPersonalModelDefaults"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: graphql.FieldConfigArgument{
			"scope":    {Type: graphql.NewNonNull(graphql.String)},
			"defaults": {Type: graphql.NewNonNull(builder.input(defaultsType))},
		},
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			defaults, err := convert[domain.ModelDefaults](params.Args["defaults"])
			if err != nil {
				return false, err
			}
			err = server.Engine.SavePersonalModelDefaults(params.Args["scope"].(string), state(params.Context).user.ID, defaults)
			return err == nil, err
		}),
	}
}
