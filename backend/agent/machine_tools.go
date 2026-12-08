package agent

import (
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

func projectAllowsMachine(project domain.Project, machineID string) bool {
	for _, assignedID := range project.MachineIDs {
		if assignedID == machineID {
			return true
		}
	}

	for _, poolID := range project.PoolIDs {
		if strings.HasPrefix(machineID, poolID+"/") {
			return true
		}
	}

	return false
}
