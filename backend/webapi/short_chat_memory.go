package webapi

import (
	"reflect"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

func (builder *schemaBuilder) shortChatMemoryFields(queries, mutations graphql.Fields) {
	server := builder.server
	memoryType := builder.output(reflect.TypeFor[domain.ShortChatMemory]())
	queries["shortChatMemory"] = &graphql.Field{
		Type: memoryType,
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			memory, err := server.Store.ShortChatMemory(params.Context, state(params.Context).user.ID)
			return mapOf(memory), err
		}),
	}
	mutations["updateShortChatMemory"] = &graphql.Field{
		Type: memoryType,
		Args: graphql.FieldConfigArgument{
			"revision": {Type: graphql.NewNonNull(graphql.Int)},
			"action":   {Type: graphql.NewNonNull(graphql.String)},
			"id":       {Type: graphql.String},
			"text":     {Type: graphql.String},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			id, _ := params.Args["id"].(string)
			text, _ := params.Args["text"].(string)
			memory, _, err := server.Store.EditMemory(params.Context, state(params.Context).user.ID, "", "", datastore.MemoryEdit{
				Revision: params.Args["revision"].(int), Action: params.Args["action"].(string), ID: id, Text: text,
			})
			return mapOf(memory), err
		}),
	}
}
