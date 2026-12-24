package agent

import (
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

func (engine *Engine) SetProjectMemberAccess(projectID, ownerID, memberID string, add, readOnly bool) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()

	var project domain.Project
	if err := engine.Store.Load("project", projectID, &project); err != nil || project.Owner() != ownerID {
		return errors.New("project owner required")
	}
	if project.Archived {
		return errors.New("project is archived")
	}
	if err := engine.projectAvailable(projectID); err != nil {
		return err
	}
	if memberID == ownerID {
		return errors.New("the project owner cannot be added or removed as a member")
	}

	permission := ""
	if add {
		account, err := engine.Store.UserAccount(memberID)
		if err != nil || account.Disabled {
			return errors.New("active user not found")
		}
		permission = "editor"
		if readOnly {
			permission = "reader"
		}
	}
	if err := engine.Store.SetRecipient(projectID, memberID, permission); err != nil {
		return err
	}
	engine.Emit("resources", "", nil)
	return nil
}
