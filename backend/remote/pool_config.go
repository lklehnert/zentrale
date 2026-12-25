package remote

import (
	"bytes"
	"errors"
	"fmt"
	"io"
	"slices"
	"strings"

	"github.com/lklehnert/zentrale/domain"
	"go.yaml.in/yaml/v3"
)

// ParsePool accepts exactly one YAML document. Unknown fields are errors so a
// misspelled limit or sandbox setting cannot silently weaken the configuration.
func ParsePool(configuration string) (domain.Pool, error) {
	pool, err := decodePoolConfiguration(configuration)
	if err != nil {
		return domain.Pool{}, err
	}

	pool = WithPoolDefaults(pool)
	if err := validate("pool", pool); err != nil {
		return domain.Pool{}, err
	}

	if _, err := parsePoolKnownHosts(pool.KnownHosts); err != nil {
		return domain.Pool{}, err
	}

	if err := normalizePoolMachines(&pool); err != nil {
		return domain.Pool{}, err
	}

	return pool, nil
}

// FormatPoolYAML reconstructs editable YAML for pools without stored source.
// Members inherit settings again when the exported YAML is edited and imported.
func FormatPoolYAML(pool domain.Pool) (string, error) {
	// Removing a jump host can leave an older pool with fewer members than its limit.
	pool.MaxMachines = min(pool.MaxMachines, len(pool.Machines))
	pool.Machines = slices.Clone(pool.Machines)
	sandbox := pool.Sandbox
	if sandbox == "" {
		sandbox = SandboxAutomatic
	}
	for index := range pool.Machines {
		machine := &pool.Machines[index]
		machine.WorkspaceRoot = ""
		if slices.Equal(machine.Storage, pool.Storage) {
			machine.Storage = nil
		}
		if slices.Equal(machine.QuotaCommand, pool.QuotaCommand) {
			machine.QuotaCommand = nil
		}
		if machine.Sandbox == sandbox {
			machine.Sandbox = ""
		}
		if pool.SingleUser {
			machine.SingleUser = false
		}
	}

	var output bytes.Buffer
	encoder := yaml.NewEncoder(&output)
	encoder.SetIndent(2)
	if err := encoder.Encode(pool); err != nil {
		return "", err
	}
	return output.String(), encoder.Close()
}

// A pool uses one shared root on every member, including projects created later.
func WithPoolDefaults(pool domain.Pool) domain.Pool {
	if pool.WorkspaceRoot == "" && pool.SharedHome {
		pool.WorkspaceRoot = DefaultWorkspaceRoot
	}

	return pool
}

func decodePoolConfiguration(configuration string) (domain.Pool, error) {
	var pool domain.Pool
	decoder := yaml.NewDecoder(strings.NewReader(configuration))
	decoder.KnownFields(true)

	if err := decoder.Decode(&pool); err != nil {
		if strings.Contains(err.Error(), "field key_id not found") ||
			strings.Contains(err.Error(), "field keyId not found") {
			return domain.Pool{}, errors.New("pool SSH keys are managed automatically; remove key_id from the YAML")
		}

		return domain.Pool{}, fmt.Errorf("decode pool configuration: %w", err)
	}

	var additionalDocument any
	if err := decoder.Decode(&additionalDocument); err != io.EOF {
		return domain.Pool{}, errors.New("one YAML document expected")
	}

	return pool, nil
}

func normalizePoolMachines(pool *domain.Pool) error {
	usedIDs := make(map[string]bool, len(pool.Machines))

	for index, machine := range pool.Machines {
		if machine.WorkspaceRoot != "" && machine.WorkspaceRoot != pool.WorkspaceRoot {
			return fmt.Errorf("pool machine %q must use the pool workspace_root", machine.ID)
		}

		machine.WorkspaceRoot = pool.WorkspaceRoot

		if len(machine.Storage) == 0 {
			machine.Storage = pool.Storage
		}

		if len(machine.QuotaCommand) == 0 {
			machine.QuotaCommand = pool.QuotaCommand
		}

		if machine.Sandbox == "" {
			machine.Sandbox = pool.Sandbox
		}

		machine.SingleUser = machine.SingleUser || pool.SingleUser
		if machine.JumpHostOnly {
			return fmt.Errorf("pool machine %q: jump-only hosts must be standalone machines referenced through jumps", machine.ID)
		}
		machine = WithMachineDefaults(machine)
		if err := validate("member", machine); err != nil {
			return fmt.Errorf("pool machine %q: %w", machine.ID, err)
		}

		if usedIDs[machine.ID] {
			return fmt.Errorf("duplicate pool machine id %q", machine.ID)
		}

		usedIDs[machine.ID] = true
		pool.Machines[index] = machine
	}

	return nil
}
