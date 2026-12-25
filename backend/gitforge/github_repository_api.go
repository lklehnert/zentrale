package gitforge

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/url"
	"strings"
	"unicode"

	"github.com/lklehnert/zentrale/domain"
)

type GitHubRepositoryResponse struct {
	Repository string          `json:"repository"`
	Data       json.RawMessage `json:"data,omitempty"`
	Link       string          `json:"link,omitempty"`
}

// GitHubRepositoryAPI keeps the token and request target on the backend. The
// caller selects a saved source instead of providing a GitHub origin or token.
func (service *Service) GitHubRepositoryAPI(ctx context.Context, source domain.Source, method, endpoint string, body any) (GitHubRepositoryResponse, error) {
	switch method {
	case http.MethodGet:
		if body != nil {
			return GitHubRepositoryResponse{}, errors.New("GET requests cannot include a body")
		}
	case http.MethodPost, http.MethodPut, http.MethodPatch, http.MethodDelete:
		if source.ReadOnly {
			return GitHubRepositoryResponse{}, errors.New("this repository source is read-only")
		}
	default:
		return GitHubRepositoryResponse{}, errors.New("unsupported GitHub REST method")
	}
	suffix, err := githubRepositoryEndpoint(endpoint)
	if err != nil {
		return GitHubRepositoryResponse{}, err
	}

	const connectionID = "github"
	unlock, err := service.gates.LockContext(ctx, connectionID)
	if err != nil {
		return GitHubRepositoryResponse{}, err
	}
	defer unlock()

	var binding repositoryBinding
	if err := service.Store.Load("repository_binding", source.BindingID, &binding); err != nil ||
		binding.OwnerID != service.owner || binding.ConnectionID != connectionID ||
		binding.State != "active" || binding.SSHURL != source.URL {
		return GitHubRepositoryResponse{}, errors.New("connect this repository through GitHub in the project's repository picker")
	}
	value, err := service.authenticated(ctx, connectionID)
	if err != nil {
		return GitHubRepositoryResponse{}, err
	}
	repository, err := service.Client.repository(ctx, value, binding.RepositoryID)
	if err != nil {
		return GitHubRepositoryResponse{}, err
	}
	if repository.Identity == "" || repository.Identity != binding.Identity {
		return GitHubRepositoryResponse{}, errors.New("the repository no longer matches the GitHub connection")
	}
	repo, err := plan[domain.GitRepository](value.Public, "repo", repository.FullName, "", 0, nil)
	if err != nil {
		return GitHubRepositoryResponse{}, err
	}

	// Repository lookup follows GitHub's rename redirects and verifies the ID.
	// The actual API operation must stay on the resolved route.
	transport := *service.Client.HTTP
	transport.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	result := GitHubRepositoryResponse{Repository: repository.FullName}
	var responseHeaders http.Header
	err = service.Client.requestWithHTTP(ctx, &transport, method, service.Client.apiRoot(value)+repo.Path+suffix,
		value.AccessToken, body, false, &result.Data, &responseHeaders)
	if err != nil {
		return GitHubRepositoryResponse{}, err
	}
	result.Link = responseHeaders.Get("Link")
	return result, nil
}

func githubRepositoryEndpoint(endpoint string) (string, error) {
	invalid := errors.New("use a GitHub REST path relative to the connected repository, such as issues/123")
	target, err := url.Parse(endpoint)
	if err != nil || len(endpoint) > 4096 || target.IsAbs() || target.Host != "" ||
		strings.HasPrefix(endpoint, "/") || strings.Contains(endpoint, "#") {
		return "", invalid
	}
	var suffix string
	if target.Path != "" {
		// Reject ambiguous separators and dot segments before joining the request
		// to the repository. Append the validated escaped path verbatim.
		for _, segment := range strings.Split(target.EscapedPath(), "/") {
			part, err := url.PathUnescape(segment)
			if err != nil || part == "" || part == "." || part == ".." ||
				strings.ContainsAny(part, "/\\%") || strings.ContainsFunc(part, unicode.IsControl) {
				return "", invalid
			}
		}
		suffix = "/" + target.EscapedPath()
	}
	query, err := url.ParseQuery(target.RawQuery)
	if err != nil {
		return "", invalid
	}
	if len(query) != 0 {
		suffix += "?" + query.Encode()
	}
	return suffix, nil
}
