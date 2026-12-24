package webapi

import (
	"database/sql"
	"errors"
	"reflect"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/domain"
)

func (builder *schemaBuilder) modelChoiceName(kind string) graphql.FieldResolveFn {
	return func(params graphql.ResolveParams) (any, error) {
		choice, _ := params.Source.(map[string]any)
		providerID, _ := choice["providerId"].(string)
		modelID, _ := choice["modelId"].(string)
		if providerID == "" || modelID == "" {
			return nil, nil
		}

		id := providerID
		if kind == "model" {
			id += ":" + modelID
		}

		var entry struct {
			Name string `json:"name"`
		}
		if err := builder.server.Store.LoadFields(kind, id, &entry, []string{"name"}); err != nil {
			if errors.Is(err, sql.ErrNoRows) {
				return nil, nil
			}
			return nil, err
		}
		return entry.Name, nil
	}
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
			return mapOf(agent.ModelPresetPolicy{Presets: presets, Defaults: defaults}), err
		}),
	}
	queries["modelPresetPolicy"] = &graphql.Field{
		Type: builder.output(policyType), Args: gitStringArgs("scope"),
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			policy, err := server.Engine.ModelPresetPolicy(params.Args["scope"].(string))
			return mapOf(policy), err
		}),
	}
	queries["personalModelDefaults"] = &graphql.Field{
		Type: builder.output(defaultsType), Args: gitStringArgs("scope"),
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			defaults, err := server.Engine.PersonalModelDefaults(params.Args["scope"].(string), state(params.Context).user.ID)
			return mapOf(defaults), err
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
			return mapList(presets), nil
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

// Project only capabilities for an already accessible model choice. Provider
// credentials and account configuration stay outside the GraphQL projection.
func (builder *schemaBuilder) modelCapability(kindOnly bool) graphql.FieldResolveFn {
	return func(p graphql.ResolveParams) (any, error) {
		source, _ := p.Source.(map[string]any)
		providerID, _ := source["providerId"].(string)
		modelID, _ := source["modelId"].(string)
		if providerID == "" || modelID == "" {
			return nil, nil
		}
		var provider domain.Provider
		if err := builder.server.Store.LoadFields("provider", providerID, &provider, []string{"kind"}); err != nil {
			if errors.Is(err, sql.ErrNoRows) {
				return nil, nil
			}
			return nil, err
		}
		if kindOnly {
			return provider.Kind, nil
		}
		var model domain.LanguageModel
		if err := builder.server.Store.LoadFields("model", providerID+":"+modelID, &model, []string{"reasoningLevels"}); err != nil {
			if errors.Is(err, sql.ErrNoRows) {
				return nil, nil
			}
			return nil, err
		}
		if len(model.ReasoningLevels) > 0 {
			return model.ReasoningLevels, nil
		}
		return domain.ReasoningLevels(provider.Kind, modelID), nil
	}
}
