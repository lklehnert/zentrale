package gitforge

import (
	"context"
	"errors"
	"io"
	"net/http"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

// No user-provided host, credentials, or redirects reach the HTTP client.
var githubTaskClient = &http.Client{
	Timeout:       5 * time.Second,
	CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
}

func FetchGitHubTaskSource(ctx context.Context, raw string) (domain.TaskSource, error) {
	return fetchGitHubTaskSource(ctx, githubTaskClient, raw)
}

func fetchGitHubTaskSource(ctx context.Context, client *http.Client, raw string) (domain.TaskSource, error) {
	var source domain.TaskSource

	github := domain.GitConnection{Kind: "github"}
	requested, err := plan[domain.TaskSource](github, "task", raw, "", 0, nil)
	if err != nil {
		return source, err
	}
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, "https://api.github.com"+requested.Path, nil)
	if err != nil {
		return source, err
	}
	request.Header.Set("Accept", "application/vnd.github+json")
	request.Header.Set("User-Agent", "Zentrale")
	response, err := client.Do(request)
	if err != nil {
		return source, errors.New("Could not reach GitHub to load the task source")
	}
	defer response.Body.Close()
	if response.StatusCode == http.StatusNotFound || response.StatusCode == http.StatusGone {
		return source, errors.New("GitHub issue or pull request not found; only public sources are supported")
	}
	if response.StatusCode != http.StatusOK {
		return source, errors.New("GitHub could not load the task source; try again or remove the link")
	}

	const maxResponse = 1 << 20
	body, err := io.ReadAll(io.LimitReader(response.Body, maxResponse+1))
	if err != nil || len(body) > maxResponse {
		return source, errors.New("Could not read the GitHub task source")
	}
	reply, err := plan[domain.TaskSource](github, "task", raw, "", 1, body)
	return reply.Item, err
}
