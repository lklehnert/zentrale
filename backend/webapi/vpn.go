package webapi

import (
	"reflect"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/vpn"
)

func (builder *schemaBuilder) vpnFields(queries, mutations graphql.Fields) {
	server := builder.server
	settings := builder.output(reflect.TypeFor[vpn.VPNSettings]())
	queries["vpnSettings"] = &graphql.Field{Type: settings, Resolve: adminOnly(func(_ graphql.ResolveParams) (any, error) {
		current, err := server.VPN.Status()
		return mapOf(current), err
	})}
	mutations["configureVpn"] = &graphql.Field{Type: settings, Args: graphql.FieldConfigArgument{
		"action": {Type: graphql.NewNonNull(graphql.String)}, "profile": {Type: graphql.String},
	}, Resolve: adminOnly(func(p graphql.ResolveParams) (any, error) {
		action := p.Args["action"].(string)
		profile, _ := p.Args["profile"].(string)
		current, err := server.VPN.Change(p.Context, action, profile)
		return mapOf(current), err
	})}
}
