package webapi

import (
	"context"
	"errors"
	"strings"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/domain"
)

var errResourceUnavailable = errors.New("resource not found or not available")

func resourceScope(user domain.User, personal bool) (string, error) {
	if personal {
		return user.ID, nil
	}
	if !user.IsAdmin() {
		return "", errAdministratorRequired
	}
	return "", nil
}

func scopedArgument(args graphql.FieldConfigArgument) graphql.FieldConfigArgument {
	args["personal"] = &graphql.ArgumentConfig{Type: graphql.Boolean, DefaultValue: false}
	return args
}

func requestedResourceScope(params graphql.ResolveParams) (string, error) {
	personal, _ := params.Args["personal"].(bool)
	return resourceScope(state(params.Context).user, personal)
}

func savedResourceScope(ctx context.Context, requested string) (string, error) {
	user := state(ctx).user
	if requested != "" && requested != user.ID {
		return "", errResourceUnavailable
	}
	return resourceScope(user, requested != "" || !user.IsAdmin())
}

func (server *Server) manageScopedResource(user domain.User, kind, id string) error {
	var resource struct {
		OwnerID string `json:"ownerId"`
	}
	if err := server.Store.LoadFields(kind, id, &resource, []string{"ownerId"}); err != nil {
		return errResourceUnavailable
	}
	return manageResourceScope(user, resource.OwnerID)
}

func manageResourceScope(user domain.User, ownerID string) error {
	if ownerID == "" {
		if !user.IsAdmin() {
			return errAdministratorRequired
		}
	} else if ownerID != user.ID {
		return errResourceUnavailable
	}
	return nil
}

func (server *Server) manageProviderLogin(user domain.User, id string) error {
	login, err := server.Engine.ProviderLogin(id)
	if err != nil || login == nil {
		return errResourceUnavailable
	}
	return server.manageScopedResource(user, "provider", login.ProviderID)
}

func (server *Server) manageSSHKey(user domain.User, id int) error {
	owner, err := server.Store.SSHKeyOwner(id)
	if err != nil || (owner != "" && owner != user.ID) {
		return errResourceUnavailable
	}
	if owner == "" && !user.IsAdmin() {
		return errAdministratorRequired
	}
	return nil
}

func (server *Server) protectScopedResources(queries, mutations graphql.Fields) {
	guardField(mutations["testPool"], "id", func(user domain.User, id string) error {
		return server.manageScopedResource(user, "pool", id)
	})
	for _, name := range []string{"saveModelMetadata", "refreshModels", "beginProviderLogin", "disconnectProvider", "testProvider", "saveModelPolicy"} {
		guardField(mutations[name], "providerId", func(user domain.User, id string) error {
			return server.manageScopedResource(user, "provider", id)
		})
	}
	guardField(queries["modelPolicy"], "providerId", func(user domain.User, id string) error {
		return server.manageScopedResource(user, "provider", id)
	})
	for _, name := range []string{"pollProviderLogin", "cancelProviderLogin"} {
		guardField(mutations[name], "id", server.manageProviderLogin)
	}
	guardField(mutations["testMachine"], "id", func(user domain.User, id string) error {
		if pool, _, pooled := strings.Cut(id, "/"); pooled {
			return server.manageScopedResource(user, "pool", pool)
		}
		return server.manageScopedResource(user, "machine", id)
	})
}

func (server *Server) modelCatalogOwner(user domain.User, projectID string) (string, error) {
	if projectID == "" {
		return user.ID, nil
	}
	project, access, _, err := server.Store.WorkspaceForUser(user.ID, projectID, false)
	if err != nil || !access.CanWrite() {
		return "", errProjectUnavailable
	}
	return project.Owner(), nil
}

func (server *Server) modelCatalogProvider(params graphql.ResolveParams) (domain.Provider, error) {
	projectID, _ := params.Args["projectId"].(string)
	owner, err := server.modelCatalogOwner(state(params.Context).user, projectID)
	if err != nil {
		return domain.Provider{}, err
	}
	var provider domain.Provider
	id := params.Args["providerId"].(string)
	fields := []string{"ownerId", "kind", "name"}
	if err := server.Store.LoadFields("provider", id, &provider, fields); err != nil ||
		(provider.OwnerID != "" && provider.OwnerID != owner) {
		return domain.Provider{}, errResourceUnavailable
	}
	if provider.OwnerID != "" && provider.OwnerID != state(params.Context).user.ID {
		modelID, _ := params.Args["modelId"].(string)
		if err := server.requireProjectModel(projectID, id, modelID); err != nil {
			return domain.Provider{}, err
		}
	}
	provider.ID = id
	return provider, nil
}

func (server *Server) requireProjectModel(projectID, providerID, modelID string) error {
	found, err := server.Store.ProjectHasModel(projectID, providerID, modelID)
	if err != nil {
		return err
	}
	if !found {
		return errResourceUnavailable
	}
	return nil
}
