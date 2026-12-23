package webapi

import (
	"reflect"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/agent"
)

func (builder *schemaBuilder) webSettingsFields(queries, mutations graphql.Fields) {
	engine := builder.server.Engine
	settings := builder.output(reflect.TypeFor[agent.WebSettings]())
	queries["webSettings"] = &graphql.Field{
		Type: settings,
		Resolve: adminOnly(func(_ graphql.ResolveParams) (any, error) {
			current, err := engine.WebSettings()
			return mapOf(current), err
		}),
	}
	mutations["saveWebSettings"] = &graphql.Field{
		Type: settings,
		Args: graphql.FieldConfigArgument{
			"provider":    {Type: graphql.NewNonNull(graphql.String)},
			"parallelKey": {Type: graphql.String},
			"tinfoilKey":  {Type: graphql.String},
		},
		Resolve: adminOnly(func(p graphql.ResolveParams) (any, error) {
			key := func(name string) *string {
				if value, ok := p.Args[name].(string); ok {
					return &value
				}
				return nil
			}
			saved, err := engine.SaveWebSettings(p.Args["provider"].(string), key("parallelKey"), key("tinfoilKey"))
			return mapOf(saved), err
		}),
	}
}
