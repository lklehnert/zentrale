package agent

import (
	"github.com/lklehnert/zentrale/domain"
)

// ProjectTaskOptions configure an explicitly created project conversation.
type ProjectTaskOptions struct {
	TaskSources      []domain.TaskSource
	SeparateWorktree bool
}

func taskCheckoutPath(project domain.Project) string {
	if len(project.RepositoryCheckoutPaths) == 1 {
		return project.RepositoryCheckoutPaths[0]
	}
	return "."
}
