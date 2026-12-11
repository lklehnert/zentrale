package agent

import (
	"context"
	"encoding/pem"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

func sourceDirectory(project domain.Project, source domain.Source) (string, error) {
	if source.ProjectRoot {
		return remote.WorkspaceRelative(project.Directory, "")
	}

	return remote.WorkspaceRelative(project.Directory, source.Name)
}

func (engine *Engine) sourceGitConfiguration(
	ctx context.Context,
	source domain.Source,
	directory string,
) (map[string]any, error) {
	var httpURLs []string
	if source.BindingID != "" {
		var project domain.Project
		if err := engine.Store.Load("project", source.ProjectID, &project); err != nil {
			return nil, err
		}
		service := engine.GitFor(project.Owner())
		if err := service.RefreshRepositoryAuthorization(ctx, source.BindingID, source.URL); err != nil {
			return nil, err
		}
		var err error
		httpURLs, err = service.RepositoryHTTPURLs(source.BindingID, source.URL)
		if err != nil {
			return nil, err
		}
	}

	privateKey, err := engine.Store.PrivateKey(source.KeyID)
	if err != nil {
		return nil, err
	}

	knownHosts, hostKey, err := engine.gitKnownHosts(ctx, source)
	if err != nil {
		return nil, err
	}
	return map[string]any{
		"key": string(pem.EncodeToMemory(&pem.Block{
			Type:  "EC PRIVATE KEY",
			Bytes: privateKey,
		})),
		"known":             knownHosts,
		"repositoryHostKey": hostKey,
		"url":               source.URL,
		"httpUrls":          httpURLs,
		"directory":         directory,
		"readOnly":          source.ReadOnly,
	}, nil
}
