package webapi

import (
	"slices"

	"github.com/graphql-go/graphql"
	"github.com/graphql-go/graphql/language/ast"
)

// Diffs are UI records, not part of the provider transcript. Load them once per
// requested message batch, rather than issuing a query for each nested field.
func (server *Server) attachFileChanges(agentID string, messages []map[string]any, info graphql.ResolveInfo) error {
	fields := nestedResourceFields(info, "change")
	for _, field := range nestedResourceFields(info, "changes") {
		if !slices.Contains(fields, field) {
			fields = append(fields, field)
		}
	}
	return server.Store.AddMessageDetails(agentID, messages, nestedResourceFields(info, "activities") != nil, fields)
}

func nestedResourceFields(info graphql.ResolveInfo, name string) []string {
	nested := info
	nested.FieldASTs = nil
	visited := map[string]bool{}
	var visit func(*ast.SelectionSet)
	visit = func(selection *ast.SelectionSet) {
		if selection == nil {
			return
		}

		for _, entry := range selection.Selections {
			switch field := entry.(type) {
			case *ast.Field:
				if field.Name.Value == name {
					nested.FieldASTs = append(nested.FieldASTs, field)
				}
			case *ast.InlineFragment:
				visit(field.SelectionSet)
			case *ast.FragmentSpread:
				if !visited[field.Name.Value] {
					visited[field.Name.Value] = true

					if fragment, ok := info.Fragments[field.Name.Value].(*ast.FragmentDefinition); ok {
						visit(fragment.SelectionSet)
					}
				}
			}
		}
	}

	for _, field := range info.FieldASTs {
		visit(field.SelectionSet)
	}

	if len(nested.FieldASTs) == 0 {
		return nil
	}

	return requestedResourceFields(nested, false)
}
