package agent

import (
	"errors"
	"strings"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

func (engine *Engine) DeletePoolFor(user domain.User, id string) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	if err := engine.ctx.Err(); err != nil {
		return err
	}
	var pool domain.Pool
	if err := engine.Store.LoadFields("pool", id, &pool, []string{"ownerId"}); err != nil ||
		(pool.OwnerID != "" && pool.OwnerID != user.ID) ||
		(pool.OwnerID == "" && !user.IsAdmin()) {
		return errors.New("resource not found or not available")
	}
	return engine.deleteMachineCascade("pool", id)
}

func (engine *Engine) Delete(kind, id string) error {
	if kind == "provider" {
		unlock := engine.accountGates.Lock(id)
		defer unlock()
	}
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	if err := engine.ctx.Err(); err != nil {
		return err
	}

	if kind == "agent" {
		return engine.deleteAgent(id, false)
	}
	if kind == "project" {
		return engine.deleteProject(id, "")
	}
	if kind == "machine" || kind == "pool" {
		return engine.deleteMachineCascade(kind, id)
	}

	switch kind {
	case "machine", "pool", "project", "source", "provider":
	default:
		return errors.New("unsupported deletion")
	}

	if err := engine.checkResourceReferences(kind, id); err != nil {
		return err
	}

	if kind == "source" {
		var source domain.Source
		if err := engine.Store.Load("source", id, &source); err != nil {
			return err
		}
		if err := engine.projectAvailable(source.ProjectID); err != nil {
			return err
		}

		if source.ProjectRoot {
			var project domain.Project
			if err := engine.Store.Load("project", source.ProjectID, &project); err != nil {
				return err
			}

			project.GitConnectionID, project.RepositoryID, project.RepositoryName = "", "", ""
			project.RepositorySSHURL, project.RepositorySSHKeyID = "", 0

			if err := engine.Store.SaveProjectRepository(project, nil); err != nil {
				return err
			}
		}
	}

	if kind == "provider" {

		engine.catalogRevisions[id]++
		engine.stopLoginPolling("provider:"+id, "")

		if err := engine.clearProviderLogins(id); err != nil {
			return err
		}

		if err := engine.Store.DeleteCredential("google_provider/" + id); err != nil {
			return err
		}
		if err := engine.Store.DeleteCredential("modal_provider/" + id); err != nil {
			return err
		}

		for _, collection := range []string{"model", "model_metadata"} {
			if err := engine.Store.ReplaceCollection(collection, id, nil); err != nil {
				return err
			}
		}
	}

	if err := engine.Store.Remove(kind, id); err != nil {
		return err
	}
	if kind == "provider" {
		engine.cancelModalDeployment(id)
	}
	engine.Emit("resources", "", nil)

	return nil
}

func (engine *Engine) checkResourceReferences(kind, id string) error {
	for _, dependent := range []string{"machine", "pool", "project", "source", "agent", "microvm"} {
		resources, err := engine.listAll(dependent, nil)
		if err != nil {
			return err
		}

		for _, resource := range resources {
			if dependent == kind && stringArg(resource, "id") == id {
				continue
			}

			if kind == "project" && stringArg(resource, "projectId") == id {
				if dependent == "microvm" && stringArg(resource, "agentId") == remote.EditorScopeID(id, "") {
					continue
				}

				return errors.New("project is still referenced")
			}

			if kind == "provider" && stringArg(resource, "providerId") == id {
				return errors.New("provider is still referenced")
			}

			if kind != "machine" && kind != "pool" {
				continue
			}

			references, err := machineReferences(dependent, resource)
			if err != nil {
				return err
			}

			for _, reference := range references {
				if reference == id || strings.HasPrefix(reference, id+"/") {
					return errors.New("resource is still referenced")
				}
			}
		}
	}

	return nil
}

func machineReferences(kind string, resource map[string]any) ([]string, error) {
	switch kind {
	case "project":
		var project domain.Project
		if err := decode(JSON(resource), &project); err != nil {
			return nil, err
		}

		return append(project.MachineIDs, project.PoolIDs...), nil
	case "machine":
		var machine domain.Machine
		if err := decode(JSON(resource), &machine); err != nil {
			return nil, err
		}

		return machine.Jumps, nil
	case "pool":
		var pool domain.Pool
		if err := decode(JSON(resource), &pool); err != nil {
			return nil, err
		}

		var references []string

		for _, machine := range pool.Machines {
			references = append(references, machine.Jumps...)
		}

		return references, nil
	case "agent", "microvm":
		return []string{stringArg(resource, "machineId")}, nil
	default:
		return nil, nil
	}
}
