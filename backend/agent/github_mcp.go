package agent

import (
	"context"
	"errors"
	"net/http"
	"slices"
	"strings"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/gitforge"
	"github.com/lklehnert/zentrale/providers"
)

var githubTools = []providers.Tool{
	{
		Name: "read_repository",
		Description: "Read the GitHub REST API with the connected GitHub account. Supports pull requests, issues, workflow runs, " +
			"releases and security alerts. For open Dependabot alerts use dependabot/alerts?state=open.",
		Schema: objectSchema(map[string]any{
			"repository": textProperty("Connected owner/repository. Omit for the project repository or the only connected repository."),
			"path":       textProperty("Path and optional query relative to this repository, such as pulls/123 or actions/runs?per_page=10. Leave empty for repository metadata."),
		}),
	},
	{
		Name: "write_repository",
		Description: "Make an explicitly requested change through the GitHub REST API in a connected repository. " +
			"Supports creating and updating issues or pull requests, merging, workflow dispatch, releases and updating Dependabot alerts. " +
			"Check the documented method and body and verify the outcome before retrying an uncertain write.",
		Schema: objectSchema(map[string]any{
			"repository": textProperty("The connected owner/repository to change."),
			"method":     map[string]any{"type": "string", "enum": []string{"POST", "PUT", "PATCH", "DELETE"}},
			"path":       textProperty("Path relative to this repository, such as issues, pulls/123/merge or dependabot/alerts/6."),
			"body": map[string]any{
				"type":                 []string{"object", "array"},
				"description":          "JSON request body specified by GitHub for this operation. Omit when unused.",
				"additionalProperties": true,
				"items":                map[string]any{},
			},
		}, "repository", "method", "path"),
	},
}

// A GitHub-connected owner may access data and actions beyond the permissions
// of collaborators who can view or steer a shared project.
func (engine *Engine) githubSources(projectID string) (domain.Project, []domain.Source, error) {
	var project domain.Project
	if projectID == "" {
		return project, nil, nil
	}
	if err := engine.Store.Load("project", projectID, &project); err != nil {
		return project, nil, err
	}
	shared, err := engine.Store.HasRecipients(projectID, false)
	if err != nil {
		return project, nil, err
	}
	if shared || project.Archived {
		return project, nil, nil
	}
	rows, err := engine.listAll("source", &projectID)
	if err != nil {
		return project, nil, err
	}
	var sources []domain.Source
	if err := decode(JSON(rows), &sources); err != nil {
		return project, nil, err
	}
	return project, slices.DeleteFunc(sources, func(source domain.Source) bool {
		host, err := domain.RepositorySSHAddress(source.URL)
		return source.BindingID == "" || err != nil || !gitforge.UsesPublishedSSHHostKeys(host)
	}), nil
}

func (engine *Engine) githubTool(ctx context.Context, projectID, tool string, args map[string]any) (gitforge.GitHubRepositoryResponse, error) {
	project, sources, err := engine.githubSources(projectID)
	if err != nil {
		return gitforge.GitHubRepositoryResponse{}, err
	}
	repository := strings.TrimSpace(stringArg(args, "repository"))
	method := http.MethodGet
	endpoint, hasEndpoint := args["path"].(string)
	if tool == "write_repository" {
		method = stringArg(args, "method")
		if repository == "" || method == http.MethodGet || !hasEndpoint {
			return gitforge.GitHubRepositoryResponse{}, errors.New("specify the connected owner/repository, relative API path and write method")
		}
	}
	for _, source := range sources {
		if strings.EqualFold(repository, source.RepositoryName) ||
			repository == "" && (source.ProjectRoot || len(sources) == 1) {
			return engine.GitFor(project.Owner()).GitHubRepositoryAPI(ctx, source, method, endpoint, args["body"])
		}
	}
	return gitforge.GitHubRepositoryResponse{}, errors.New("select a connected GitHub repository in this private project")
}
