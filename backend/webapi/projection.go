package webapi

import (
	"maps"
	"slices"
	"strings"

	"github.com/graphql-go/graphql"
	"github.com/graphql-go/graphql/language/ast"
)

// Shared by top-level columns and nested activity and patch selections.
func visitFields(info graphql.ResolveInfo, apply func(*ast.Field)) {
	visited := map[string]bool{}
	var visit func(*ast.SelectionSet)
	visit = func(selection *ast.SelectionSet) {
		if selection == nil {
			return
		}

		for _, item := range selection.Selections {
			switch node := item.(type) {
			case *ast.Field:
				if !strings.HasPrefix(node.Name.Value, "__") {
					apply(node)
				}
			case *ast.InlineFragment:
				visit(node.SelectionSet)
			case *ast.FragmentSpread:
				if visited[node.Name.Value] {
					continue
				}

				visited[node.Name.Value] = true

				if fragment, valid := info.Fragments[node.Name.Value].(*ast.FragmentDefinition); valid {
					visit(fragment.SelectionSet)
				}
			}
		}
	}

	for _, field := range info.FieldASTs {
		visit(field.SelectionSet)
	}

}

// Project before decoding so large provider payloads stay in SQLite.
func requestedResourceFields(info graphql.ResolveInfo, provider bool) []string {
	selected := map[string]bool{}
	visitFields(info, func(field *ast.Field) { selected[field.Name.Value] = true })
	if selected["change"] || selected["changes"] || selected["activities"] || selected["lineageId"] {
		selected["id"] = true
	}
	if selected["contextWindow"] {
		selected["providerId"] = true
		selected["modelId"] = true
		selected["chatOwnerId"] = true
		selected["role"] = true
	}

	if provider {
		if selected["connected"] || selected["accountLabel"] {
			selected["authMode"] = true
		}

		// These private fields are consumed by the resolver and removed before
		// output. Neither is present in the public GraphQL type.
		if selected["connected"] {
			selected["credential"] = true
			selected["oauth"] = true
			selected["catalogStatus"] = true
			selected["modalModelId"] = true
		}

		if selected["accountLabel"] {
			selected["oauth"] = true
		}
	}

	// A nil projection would select the entire document for __typename alone.
	if len(selected) == 0 {
		return []string{}
	}
	return slices.Sorted(maps.Keys(selected))
}

// Fetch each side table at most once per page, including aliased fragments.
func (server *Server) attachFileChanges(agentID string, messages []map[string]any, info graphql.ResolveInfo) error {
	nested := info
	nested.FieldASTs = nil
	activities := false
	visitFields(info, func(field *ast.Field) {
		switch field.Name.Value {
		case "change", "changes":
			nested.FieldASTs = append(nested.FieldASTs, field)
		case "activities":
			activities = true
		}
	})
	return server.Store.AddMessageDetails(agentID, messages, activities, requestedResourceFields(nested, false))
}
