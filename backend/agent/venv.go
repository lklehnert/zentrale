package agent

import (
	"context"
	"errors"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

func (engine *Engine) createShortChatVenv(ctx context.Context, chat domain.Agent, args map[string]any) (any, error) {
	packages, err := stringsArg(args, "packages")
	if err != nil {
		return nil, err
	}
	if err := remote.ValidateShortChatPackages(packages); err != nil {
		return nil, err
	}
	request := interaction{
		Action: "venv_create", Arguments: map[string]any{"packages": packages, "index": "https://pypi.org/simple"},
		Network: len(packages) > 0, Justification: stringArg(args, "justification"),
	}
	machineID, poolID, err := engine.reviewedShortChatTarget(ctx, chat, request)
	if err != nil {
		return nil, err
	}
	venv := ".venv-" + NewID()
	_, err = engine.withShortChatVM(ctx, chat, machineID, poolID, func(ctx context.Context, connection *remote.Connection, machine domain.Machine, userScope, chatDirectory string) (string, error) {
		return remote.InstallShortChatVenv(ctx, connection, machine, userScope, chatDirectory, venv, packages)
	})
	if err != nil {
		return nil, err
	}
	return map[string]any{"venv": venv, "python": "./" + venv + "/bin/python", "packages": packages}, nil
}

func (engine *Engine) createVenv(
	ctx context.Context,
	agentRecord domain.Agent,
	args map[string]any,
	network bool,
) (any, error) {
	packages, err := stringsArg(args, "packages")
	if err != nil {
		return nil, err
	}

	if len(packages) > 0 && !network {
		return nil, errors.New("package installation requires network=true")
	}

	id := NewID()
	temporary, err := engine.temporaryDirectory(agentRecord.ID)
	if err != nil {
		return nil, err
	}

	name := "venv-" + id
	hostDirectory := temporary + "/" + name
	command := "python3 -m venv \"$TMPDIR\"/" + remote.Quote(name)

	if len(packages) > 0 {
		command += " && \"$TMPDIR\"/" + remote.Quote(name+"/bin/pip") + " install --"

		for _, pkg := range packages {
			command += " " + remote.Quote(pkg)
		}
	}

	// Save ownership first so partial creation is cleaned up on errors as well.
	connection, machine, _, err := engine.connect(ctx, agentRecord)
	if err != nil {
		return nil, err
	}

	connection.Close()
	record := map[string]any{
		"id":        id,
		"agentId":   agentRecord.ID,
		"path":      hostDirectory,
		"machineId": machine.ID,
	}
	if err := engine.Store.Save("venv", id, agentRecord.ID, record); err != nil {
		return nil, err
	}

	result, err := engine.execute(ctx, agentRecord, command, network)
	if err != nil {
		return nil, err
	}

	// Cleanup retains the host-backed path; callers receive the runtime path.
	paths := remote.PathsForExecution(machine, stringArg(result.(map[string]any), "sandbox"), "", temporary)
	directory := paths.TemporaryDirectory + "/" + name

	return map[string]any{"id": id, "venv": directory, "execution": result}, nil
}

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
