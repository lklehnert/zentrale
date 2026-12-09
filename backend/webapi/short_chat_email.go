package webapi

import (
	"reflect"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/agent"
)

func (builder *schemaBuilder) shortChatEmailFields(queries, mutations graphql.Fields) {
	engine := builder.server.Engine
	settings := reflect.TypeFor[agent.ShortChatEmailSettings]()
	queries["shortChatEmailSettings"] = &graphql.Field{
		Type: builder.output(settings),
		Resolve: adminOnly(func(_ graphql.ResolveParams) (any, error) {
			config, err := engine.ShortChatEmailSettings()
			return mapOf(config), err
		}),
	}
	mutations["saveShortChatEmailSettings"] = &graphql.Field{
		Type: builder.output(settings),
		Args: graphql.FieldConfigArgument{
			"input":        {Type: graphql.NewNonNull(builder.input(settings))},
			"password":     {Type: graphql.String},
			"smtpPassword": {Type: graphql.String},
		},
		Resolve: adminOnly(func(params graphql.ResolveParams) (any, error) {
			settings, err := convert[agent.ShortChatEmailSettings](params.Args["input"])
			if err != nil {
				return nil, err
			}
			var password, smtpPassword *string
			if value, ok := params.Args["password"].(string); ok {
				password = &value
			}
			if value, ok := params.Args["smtpPassword"].(string); ok {
				smtpPassword = &value
			}
			saved, err := engine.SaveShortChatEmailSettings(settings, password, smtpPassword)
			return mapOf(saved), err
		}),
	}
}
