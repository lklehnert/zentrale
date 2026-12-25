package gitforge

import (
	"context"
	"errors"
	"regexp"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

var repositoryName = regexp.MustCompile(`^[A-Za-z0-9_.-]{1,100}$`)

func (service *Service) RefreshRepositories(connectionID string) error {
	unlock := service.gates.Lock(connectionID)
	defer unlock()

	if _, err := service.account(connectionID); err != nil {
		return err
	}

	service.cache.Delete(connectionID)

	return nil
}

func (service *Service) Repositories(
	ctx context.Context,
	connectionID, search string,
	offset int, deployKeys bool,
) (domain.GitRepositoryPage, error) {
	unlock, err := service.gates.LockContext(ctx, connectionID)
	if err != nil {
		return domain.GitRepositoryPage{}, err
	}
	defer unlock()

	value, err := service.authenticated(ctx, connectionID)
	if err != nil {
		return domain.GitRepositoryPage{}, err
	}

	if offset < 0 {
		return domain.GitRepositoryPage{}, errors.New("negative repository offset")
	}

	rawCache, found := service.cache.Load(connectionID)
	cache, _ := rawCache.(repositoryCache)
	if !found || service.Now().Sub(cache.At) > 5*time.Minute {
		page, err := fetch[domain.GitRepository](ctx, service.Client, value, "repos", "", nil)
		if err != nil {
			return domain.GitRepositoryPage{}, err
		}

		cache = repositoryCache{At: service.Now(), Repositories: page.Items}
		service.cache.Store(connectionID, cache)
	}

	items := []domain.GitRepository{}
	search = strings.ToLower(strings.TrimSpace(search))

	for _, repository := range cache.Repositories {
		if (!deployKeys || repository.CanManageDeployKeys) && strings.Contains(strings.ToLower(repository.FullName), search) {
			items = append(items, repository)
		}
	}

	start := min(offset, len(items))
	end := min(start+50, len(items))

	return domain.GitRepositoryPage{Items: items[start:end], HasMore: end < len(items), NextOffset: end}, nil
}

func (service *Service) Namespaces(ctx context.Context, connectionID string) ([]domain.GitNamespace, error) {
	unlock, err := service.gates.LockContext(ctx, connectionID)
	if err != nil {
		return nil, err
	}
	defer unlock()

	value, err := service.authenticated(ctx, connectionID)
	if err != nil {
		return nil, err
	}

	return service.Client.namespaces(ctx, value)
}

func (service *Service) CreateRepository(ctx context.Context, input domain.GitRepositoryInput) (domain.GitRepository, error) {
	unlock, err := service.gates.LockContext(ctx, input.ConnectionID)
	if err != nil {
		return domain.GitRepository{}, err
	}
	defer unlock()

	input.Name = strings.TrimSpace(input.Name)

	if !repositoryName.MatchString(input.Name) || input.Name == "." || input.Name == ".." {
		return domain.GitRepository{}, errors.New("repository name must contain 1–100 letters, digits, dots, underscores or hyphens")
	}

	if input.NamespaceID == "" {
		return domain.GitRepository{}, errors.New("select an owner or organization")
	}

	value, err := service.authenticated(ctx, input.ConnectionID)
	if err != nil {
		return domain.GitRepository{}, err
	}

	// Resolve the namespace from the current account, rather than trusting a label
	// supplied by the browser. Organization policies are enforced by the provider.
	namespaces, err := service.Client.namespaces(ctx, value)
	if err != nil {
		return domain.GitRepository{}, err
	}

	allowed := false

	for _, namespace := range namespaces {
		if namespace.ID == input.NamespaceID {
			allowed = true
			break
		}
	}

	if !allowed {
		return domain.GitRepository{}, errors.New("selected repository owner is not available to this account")
	}

	created, err := fetch[domain.GitRepository](ctx, service.Client, value, "create", "", input)
	if err == nil {
		service.cache.Delete(input.ConnectionID)
	}

	return created.Item, err
}
