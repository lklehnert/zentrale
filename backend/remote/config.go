// Package remote manages SSH connections and execution on remote machines.
package remote

/*
#cgo LDFLAGS: ${SRCDIR}/../agent/libzentrale_engine.a
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
bool zentrale_resource_id(_GoString_);
char *zentrale_sandbox(_GoString_,_GoString_,_GoString_);
char *zentrale_check(_GoString_,_GoString_);
void zentrale_free(char *);
*/
import "C"

import (
	"encoding/json"
	"errors"
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

const (
	SandboxAutomatic  = "auto"
	SandboxMicroVM    = "microvm"
	SandboxBubblewrap = "bwrap"
	SandboxDisabled   = "none"

	defaultSSHPort       = 22
	DefaultWorkspaceRoot = "~/.local/share/zentrale/projects"
)

func ValidID(id string) bool     { return bool(C.zentrale_resource_id(id)) }
func validTCPPort(port int) bool { return port >= 1 && port <= 65535 }

type guestInvocation struct {
	Command             string
	ProtocolIO, Network bool
}

func chatGuest(chat, operation, helper string) (guestInvocation, error) {
	var plan guestInvocation
	p := C.zentrale_sandbox(chat, operation, helper)
	if p == nil {
		return plan, errors.New("invalid conversation sandbox request")
	}
	defer C.zentrale_free(p)
	err := json.Unmarshal([]byte(C.GoString(p)), &plan)
	return plan, err
}

func check(kind, data string) error {
	msg := C.zentrale_check(kind, data)
	if msg == nil {
		return nil
	}
	defer C.zentrale_free(msg)
	return errors.New(C.GoString(msg))
}

func validate(kind string, resource any) error {
	data, err := json.Marshal(resource)
	if err != nil {
		return err
	}
	return check(kind, string(data))
}

func ValidateWorkspaceRoot(root string) error                   { return check("root", root) }
func ValidateMachine(machine domain.Machine) error              { return validate("machine", machine) }
func validateSandboxConfiguration(machine domain.Machine) error { return validate("sandbox", machine) }
func validateStorageConfiguration(volumes []domain.StorageVolume, command []string) error {
	return validate("storage", domain.Machine{Storage: volumes, QuotaCommand: command})
}

// WithMachineDefaults returns a normalized copy. Validation itself does not
// mutate configuration, so callers can safely validate an existing resource.
func WithMachineDefaults(machine domain.Machine) domain.Machine {
	if machine.WorkspaceRoot == "" && !machine.JumpHostOnly {
		machine.WorkspaceRoot = DefaultWorkspaceRoot
	}

	if machine.Port == 0 {
		machine.Port = defaultSSHPort
	}

	if machine.Sandbox == "" {
		machine.Sandbox = SandboxAutomatic
	}

	machine.GPUDevices = append([]string{}, machine.GPUDevices...)
	machine.Storage = append([]domain.StorageVolume{}, machine.Storage...)
	machine.QuotaCommand = append([]string{}, machine.QuotaCommand...)

	for index, device := range machine.GPUDevices {
		machine.GPUDevices[index] = strings.ToLower(strings.TrimSpace(device))
	}

	return machine
}

// A GPU property requests discovery; actual readiness is checked on the host.
func GPUEnabled(machine domain.Machine) bool {
	if len(machine.GPUDevices) > 0 {
		return true
	}
	for _, property := range machine.Properties {
		if strings.EqualFold(strings.TrimSpace(property), "GPU") {
			return true
		}
	}
	return false
}
