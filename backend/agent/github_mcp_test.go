package agent

import (
	"slices"
	"testing"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/domain"
)

func TestGitHubToolsAreScopedToPrivateProjectSources(t *testing.T) {
	engine, record := testEngine(t, nil)
	projectID := record.ProjectID
	for _, source := range []domain.Source{
		{ID: "connected", ProjectID: projectID, BindingID: "github-binding", URL: "git@github.com:fixture/repo.git", RepositoryName: "fixture/repo"},
		{ID: "direct", ProjectID: projectID, URL: "git@github.com:external/repo.git"},
		{ID: "another-project", ProjectID: "other", BindingID: "other-binding", URL: "git@github.com:other/repo.git", RepositoryName: "other/repo"},
	} {
		if err := engine.Store.Save("source", source.ID, source.ProjectID, source); err != nil {
			t.Fatal(err)
		}
	}
	_, sources, err := engine.githubSources(projectID)
	if err != nil || len(sources) != 1 || sources[0].ID != "connected" {
		t.Fatalf("unexpected alert sources: %v, %v", sources, err)
	}
	session := codexproxy.Session{}
	stop, err := engine.codexMCP(t.Context(), record, &session, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer stop()
	if !slices.Contains(session.MCPServers, "github") {
		t.Fatal("Codex was not offered the GitHub tool")
	}
	if _, err := engine.githubTool(t.Context(), projectID, "write_repository", map[string]any{
		"repository": "other/repo", "path": "issues", "method": "POST",
	}); err == nil {
		t.Fatal("the model could select a repository from another project")
	}

	if err := engine.Store.Patch("project", projectID, map[string]any{"memberIds": []string{"collaborator"}}); err != nil {
		t.Fatal(err)
	}
	if _, sources, err := engine.githubSources(projectID); err != nil || len(sources) != 0 {
		t.Fatalf("a shared project could read alerts with the owner's GitHub account: %v, %v", sources, err)
	}
}
