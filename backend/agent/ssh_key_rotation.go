package agent

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"slices"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

type sshRotationTarget struct {
	ID, Route string
}

func (engine *Engine) rotateSSHKeys() {
	rotations, err := engine.Store.SSHKeyRotations()
	if err != nil {
		slog.Warn("Could not load SSH key rotations", "error", err)
		return
	}
	if len(rotations) == 0 {
		return
	}
	usages, err := engine.Store.SSHKeyUsages()
	if err != nil {
		slog.Warn("Could not load SSH key assignments for rotation", "error", err)
		return
	}
	for _, rotation := range rotations {
		if engine.ctx.Err() != nil {
			return
		}
		if err := engine.rotateSSHKey(rotation, usages[rotation.KeyID]); err != nil && engine.ctx.Err() == nil {
			slog.Warn("SSH key rotation deferred", "key_id", rotation.KeyID, "error", err)
		}
	}
}

func (engine *Engine) rotateSSHKey(rotation datastore.SSHKeyRotation, uses []datastore.SSHKeyUsage) error {
	var targets []sshRotationTarget
	connector := engine.Remote.Connector
	if rotation.OldPublic == "" {
		var err error
		targets, err = engine.sshRotationTargets(rotation.KeyID, uses)
		if err != nil || len(targets) == 0 {
			return err
		}
		if len(rotation.Replacement) == 0 {
			rotation.Replacement, err = engine.Store.StageSSHKeyRotation(rotation.KeyID, rotation.Current)
			if err != nil {
				return err
			}
		}
		for _, target := range targets {
			ctx, cancel := context.WithTimeout(engine.ctx, 45*time.Second)
			err := connector.StageSSHKey(ctx, target.ID, target.Route, rotation.Current, rotation.Replacement)
			cancel()
			if err != nil {
				return fmt.Errorf("stage key on %s: %w", target.ID, err)
			}
		}
		rotation.OldPublic, err = remote.PublicKey(rotation.Current)
		if err != nil {
			return err
		}
		routes, err := json.Marshal(targets)
		if err != nil {
			return err
		}
		rotation.Routes = string(routes)
		if err := engine.activateSSHKeyRotation(rotation, targets); err != nil {
			return err
		}
		engine.Emit("resources", "", nil)
	} else if err := json.Unmarshal([]byte(rotation.Routes), &targets); err != nil {
		return err
	}

	var cleanupError error
	for _, target := range targets {
		if err := engine.ctx.Err(); err != nil {
			return err
		}
		ctx, cancel := context.WithTimeout(engine.ctx, 45*time.Second)
		err := connector.RetireSSHKey(ctx, target.ID, target.Route, rotation.OldPublic, rotation.Replacement)
		cancel()
		if err != nil {
			cleanupError = errors.Join(cleanupError, fmt.Errorf("retire key on %s: %w", target.ID, err))
		}
	}
	if cleanupError != nil {
		return cleanupError
	}
	if err := engine.Store.FinishSSHKeyRotation(rotation); err != nil {
		return err
	}
	slog.Info("SSH key rotated", "key_id", rotation.KeyID, "targets", len(targets))
	return nil
}

func (engine *Engine) activateSSHKeyRotation(rotation datastore.SSHKeyRotation, verified []sshRotationTarget) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	if err := engine.ctx.Err(); err != nil {
		return err
	}
	usages, err := engine.Store.SSHKeyUsages()
	if err != nil {
		return err
	}
	current, err := engine.sshRotationTargets(rotation.KeyID, usages[rotation.KeyID])
	if err != nil {
		return err
	}
	if !slices.Equal(current, verified) {
		return errors.New("SSH key assignments changed during rotation")
	}
	return engine.Store.ActivateSSHKeyRotation(rotation)
}

func (engine *Engine) sshRotationTargets(keyID int, uses []datastore.SSHKeyUsage) ([]sshRotationTarget, error) {
	var ids []string
	for _, use := range uses {
		switch use.Kind {
		case "machine":
			ids = append(ids, use.ID)
		case "pool":
			var pool domain.Pool
			if err := engine.Store.Load("pool", use.ID, &pool); err != nil {
				return nil, err
			}
			for _, machine := range pool.Machines {
				if machine.KeyID == keyID {
					ids = append(ids, pool.ID+"/"+machine.ID)
				}
			}
		default:
			return nil, nil // A repository can require a provider API to rotate its key.
		}
	}
	slices.Sort(ids)
	var targets []sshRotationTarget
	connector := engine.Remote.Connector
	for _, id := range slices.Compact(ids) {
		machine, err := connector.Machine(id)
		if err != nil {
			return nil, err
		}
		if machine.KeyID != keyID || machine.JumpHostOnly {
			return nil, fmt.Errorf("SSH authorization cannot be edited on %s", id)
		}
		route, err := connector.SSHRoute(id)
		if err != nil {
			return nil, err
		}
		targets = append(targets, sshRotationTarget{ID: id, Route: route})
	}
	return targets, nil
}
