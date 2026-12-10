package agent

import (
	"context"
	"errors"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

func (engine *Engine) cleanupVenv(agentRecord domain.Agent, id string) (any, error) {
	var record map[string]any
	if err := engine.Store.Load("venv", id, &record); err != nil {
		return nil, err
	}

	if record["agentId"] != agentRecord.ID {
		return nil, errors.New("venv belongs to another agent")
	}

	dir := stringArg(record, "path")
	temporary, err := engine.temporaryDirectory(agentRecord.ID)
	if err != nil {
		return nil, err
	}
	valid := strings.HasPrefix(dir, temporary+"/venv-") &&
		!strings.Contains(strings.TrimPrefix(dir, temporary+"/"), "/")
	if !valid || strings.Contains(dir, "..") {
		return nil, errors.New("invalid managed venv path")
	}

	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()

	conn, err := engine.Remote.Connector.Dial(ctx, stringArg(record, "machineId"))
	if err != nil {
		return nil, err
	}
	defer conn.Close()

	_, err = remote.Run(ctx, conn, "rm -rf -- "+remote.Quote(dir))
	if err != nil {
		return nil, err
	}

	return true, engine.Store.Remove("venv", id)
}

func (engine *Engine) cleanupVenvs(agentID string) {
	var agentRecord domain.Agent
	if engine.Store.Load("agent", agentID, &agentRecord) != nil {
		return
	}

	rows, _ := engine.listAll("venv", &agentID)

	for _, row := range rows {
		_, err := engine.cleanupVenv(agentRecord, stringArg(row, "id"))
		if err != nil {
			engine.Emit("cleanup_error", agentID, err.Error())
		}
	}
}
