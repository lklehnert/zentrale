package remote

import (
	"context"
	"crypto/sha256"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

//go:embed scripts/storage_quota.py
var quotaScript string

func ReadStorageQuota(
	ctx context.Context,
	connection *Connection,
	machine domain.Machine,
) (map[string]any, error) {
	if err := validateStorageConfiguration(machine.Storage, machine.QuotaCommand); err != nil {
		return nil, err
	}

	if len(machine.QuotaCommand) == 0 {
		return nil, errors.New("no quota_command is configured for this machine or pool")
	}

	payload, _ := json.Marshal(map[string]any{"command": machine.QuotaCommand})
	ctx, cancel := context.WithTimeout(ctx, 30*time.Second)
	defer cancel()

	output, err := RunPipe(ctx, connection, PythonCommand(quotaScript), strings.NewReader(string(payload)))
	if err != nil {
		return nil, fmt.Errorf("read host storage quota: %w", err)
	}

	var result map[string]any
	if err := json.Unmarshal([]byte(output), &result); err != nil {
		return nil, errors.New("invalid host quota result")
	}

	result["machineId"], result["command"], result["checkedAt"] = machine.ID, machine.QuotaCommand, time.Now().UTC()

	return result, nil
}

// PrepareStorage shares the workspace receipt rules: pin successful roots and
// refuse an empty replacement when another pool member loses shared storage.
func (manager *Manager) PrepareStorage(
	ctx context.Context,
	connection *Connection,
	machine domain.Machine,
	project domain.Project,
) ([]domain.StorageMount, error) {
	mounts := []domain.StorageMount{}

	if err := validateStorageConfiguration(machine.Storage, machine.QuotaCommand); err != nil {
		return nil, err
	}

	for _, volume := range machine.Storage {
		id := storageBindingID(project.ID, machine.ID, volume)
		directory, err := manager.resolveManagedDirectory(ctx, connection, machine, project, volume.Path, id, "project_storage")
		if err != nil {
			return nil, fmt.Errorf("prepare storage %s: %w", volume.ID, err)
		}

		mounts = append(mounts, storageMount(volume, directory))
	}

	return mounts, nil
}

// KnownStorageMounts reuses the exports of a prepared project without
// provisioning storage or changing the running guest's mount configuration.
func (manager *Manager) KnownStorageMounts(project domain.Project, machine domain.Machine) ([]domain.StorageMount, error) {
	var mounts []domain.StorageMount
	for _, volume := range machine.Storage {
		var binding workspaceBinding
		if err := manager.Connector.Store.Load("project_storage", storageBindingID(project.ID, machine.ID, volume), &binding); err != nil {
			return nil, err
		}
		directory := binding.Directories[machine.ID]
		if directory == "" {
			return nil, fmt.Errorf("project storage %s has not been prepared on this machine", volume.ID)
		}
		mounts = append(mounts, storageMount(volume, directory))
	}
	return mounts, nil
}

func storageMount(volume domain.StorageVolume, directory string) domain.StorageMount {
	return domain.StorageMount{ID: volume.ID, HostPath: directory, GuestPath: "/mnt/zentrale-storage/" + volume.ID}
}

func storageBindingID(projectID, machineID string, volume domain.StorageVolume) string {
	scope := "machine:" + machineID
	if poolID, _, pooled := strings.Cut(machineID, "/"); pooled && volume.Shared {
		scope = "pool:" + poolID
	}
	return fmt.Sprintf("%x", sha256.Sum256([]byte(projectID+"\x00"+scope+"\x00storage:"+volume.ID)))
}
