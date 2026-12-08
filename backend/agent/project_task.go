package agent

import (
	"github.com/lklehnert/zentrale/domain"
)

// ProjectTaskOptions configure an explicitly created project conversation.
type ProjectTaskOptions struct {
	TaskSources      []domain.TaskSource
	SeparateWorktree bool
}

func (engine *Engine) CreateProjectTaskFor(
	userID, projectID, name string,
	mainChoice, approverChoice domain.ModelChoice,
	options ProjectTaskOptions,
) (domain.Agent, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()

	return engine.createWithModels(userID, projectID, name, mainChoice, approverChoice, "", nil, options)
}

func taskCheckoutPath(project domain.Project) string {
	if len(project.RepositoryCheckoutPaths) == 1 {
		return project.RepositoryCheckoutPaths[0]
	}
	return "."
}
