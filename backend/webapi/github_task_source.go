package webapi

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/url"
	"regexp"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

var githubTaskPath = regexp.MustCompile(`^/([A-Za-z0-9][A-Za-z0-9-]{0,38})/([A-Za-z0-9_.-]{1,100})/(issues|pull)/([1-9][0-9]{0,18})/?$`)

// No user-provided host, credentials, or redirects reach the HTTP client.
var githubTaskClient = &http.Client{
	Timeout:       5 * time.Second,
	CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
}

func fetchGitHubTaskSource(ctx context.Context, client *http.Client, raw string) (domain.TaskSource, error) {
	var source domain.TaskSource
	invalidURL := errors.New("Enter an HTTPS URL for a GitHub issue or pull request")
	if len(raw) > 512 {
		return source, invalidURL
	}
	link, err := url.Parse(strings.TrimSpace(raw))
	if err != nil || link.Scheme != "https" || !strings.EqualFold(link.Host, "github.com") || link.User != nil || link.RawPath != "" {
		return source, invalidURL
	}
	parts := githubTaskPath.FindStringSubmatch(link.Path)
	if parts == nil || parts[2] == "." || parts[2] == ".." {
		return source, invalidURL
	}

	kind := "issues"
	if parts[3] == "pull" {
		kind = "pulls"
	}
	apiPath := "/repos/" + parts[1] + "/" + parts[2] + "/" + kind + "/" + parts[4]
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, "https://api.github.com"+apiPath, nil)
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
	var payload struct {
		Title       string           `json:"title"`
		Body        string           `json:"body"`
		HTMLURL     string           `json:"html_url"`
		PullRequest *json.RawMessage `json:"pull_request"`
	}
	canonical := "https://github.com" + strings.TrimSuffix(link.Path, "/")
	// Use the requested canonical URL, never response-supplied links. An issue
	// lookup for a PR can return a PR payload; require the correct link type.
	if json.Unmarshal(body, &payload) != nil || strings.TrimSpace(payload.Title) == "" ||
		!strings.EqualFold(payload.HTMLURL, canonical) || (kind == "issues" && payload.PullRequest != nil) {
		return source, errors.New("GitHub did not return the requested issue or pull request")
	}
	return domain.TaskSource{
		URL:         canonical,
		Title:       limitTaskSourceText(payload.Title, 256),
		Description: limitTaskSourceText(payload.Body, 4_000),
	}, nil
}

func limitTaskSourceText(value string, limit int) string {
	for index := range value {
		if limit == 0 {
			return value[:index] + "…"
		}
		limit--
	}
	return value
}
