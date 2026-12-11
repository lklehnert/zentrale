package gitforge

import (
	"context"
	"errors"
	"net/http"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

func TestGitHubRepositoryAPIUsesBoundRepositoryForReadsAndWrites(t *testing.T) {
	fixture := newForgeFixture(t, "github")
	fixture.connect(t)
	ctx := context.Background()
	project, err := fixture.service.SaveProject(ctx, domain.Project{
		ID: "project", GitConnectionID: "github", RepositoryID: "team/demo",
	})
	if err != nil {
		t.Fatal(err)
	}
	var source domain.Source
	if err := fixture.service.Store.Load("source", rootSourceID(project.ID), &source); err != nil {
		t.Fatal(err)
	}
	fixture.repositoryOwner = "moved"
	service := fixture.service
	alerts, err := service.GitHubRepositoryAPI(ctx, source, http.MethodGet, "dependabot/alerts?state=open", nil)
	if err != nil || alerts.Repository != "moved/demo" || !strings.Contains(string(alerts.Data), "GHSA-xxxx-xxxx-xxxx") ||
		!strings.Contains(alerts.Link, `rel="next"`) {
		t.Fatalf("expected the connected repository's paginated alerts, got %+v, %v", alerts, err)
	}
	body := map[string]string{"state": "dismissed", "dismissed_reason": "not_used"}
	updated, err := service.GitHubRepositoryAPI(ctx, source, http.MethodPatch, "dependabot/alerts/6", body)
	if err != nil || !strings.Contains(string(updated.Data), `"state":"dismissed"`) {
		t.Fatalf("expected the write to reach the connected repository: %+v, %v", updated, err)
	}
	source.ReadOnly = true
	if _, err := service.GitHubRepositoryAPI(ctx, source, http.MethodPatch, "dependabot/alerts/6", body); err == nil {
		t.Fatal("a read-only source granted write access")
	}
	source.ReadOnly = false
	_, err = service.GitHubRepositoryAPI(ctx, source, http.MethodPatch, "redirect-to-other-repository", body)
	var failure *APIError
	if !errors.As(err, &failure) || failure.Status != http.StatusTemporaryRedirect {
		t.Fatalf("a repository write must not follow redirects: %v", err)
	}
	if _, err := service.ForUser("someone-else").GitHubRepositoryAPI(ctx, source, http.MethodGet, "issues", nil); err == nil {
		t.Fatal("a different account could use the repository binding")
	}
	source.URL = "git@github.com:other/repo.git"
	if _, err := service.GitHubRepositoryAPI(ctx, source, http.MethodGet, "issues", nil); err == nil {
		t.Fatal("a different repository could reuse the source binding")
	}
}

func TestGitHubRepositoryEndpointStaysUnderRepositoryPrefix(t *testing.T) {
	for _, path := range []string{
		"https://api.github.com/repos/other/repo", "//api.github.com/user",
		"/repos/other/repo", "../other", "issues/%2e%2e/security", "issues/xx%2Fxx",
		"issues/%252e%252e", "issues/%5c..", "issues#fragment", "issues//comments",
	} {
		if _, err := githubRepositoryEndpoint(path); err == nil {
			t.Errorf("accepted out-of-scope or ambiguous endpoint %q", path)
		}
	}
	endpoint, err := githubRepositoryEndpoint("issues?state=open&per_page=5")
	if err != nil || endpoint != "/issues?per_page=5&state=open" {
		t.Fatalf("expected a relative API path and its query, got %q, %v", endpoint, err)
	}
}
