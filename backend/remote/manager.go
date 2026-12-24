package remote

import (
	"context"
	_ "embed"
	"errors"
	"fmt"
	"net"
	"path"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

type Manager struct {
	Connector *Connector
	mutex     sync.Mutex
	// Pool -> owner -> machine. Jobs hold separate leases so a background process
	// keeps its slot after its parent agent becomes idle or changes machines.
	leases         map[string]map[string]string
	poolSearchNext map[string]string
	workspaceLocks sync.Map
}

type machineCandidate struct {
	id         string
	pool       *domain.Pool
	configured *domain.Machine
}

func (manager *Manager) candidateConfiguration(candidate machineCandidate) (domain.Machine, error) {
	if candidate.pool != nil && candidate.configured != nil {
		return poolMachine(*candidate.pool, candidate.id, *candidate.configured), nil
	}

	return manager.Connector.Machine(candidate.id)
}

func NewManager(connector *Connector) *Manager {
	return &Manager{
		Connector:      connector,
		leases:         make(map[string]map[string]string),
		poolSearchNext: make(map[string]string),
	}
}

func (manager *Manager) Release(ownerID string) {
	manager.mutex.Lock()
	defer manager.mutex.Unlock()

	for _, poolLeases := range manager.leases {
		delete(poolLeases, ownerID)
	}
}

func (manager *Manager) reserve(pool domain.Pool, ownerID, machineID string) bool {
	manager.mutex.Lock()
	defer manager.mutex.Unlock()

	return manager.reserveLocked(pool, ownerID, machineID)
}

func (manager *Manager) reserveLocked(pool domain.Pool, ownerID, machineID string) bool {
	poolLeases := manager.leases[pool.ID]
	if poolLeases == nil {
		poolLeases = make(map[string]string)
		manager.leases[pool.ID] = poolLeases
	}

	activeMachines := make(map[string]bool)

	for otherOwner, leasedMachine := range poolLeases {
		if otherOwner != ownerID {
			activeMachines[leasedMachine] = true
		}
	}

	needsAnotherSlot := !activeMachines[machineID]
	if needsAnotherSlot && len(activeMachines) >= pool.MaxMachines {
		return false
	}

	poolLeases[ownerID] = machineID

	return true
}

func (manager *Manager) Hold(ownerID, jobID string) {
	manager.mutex.Lock()
	defer manager.mutex.Unlock()

	for _, poolLeases := range manager.leases {
		if machineID, exists := poolLeases[ownerID]; exists {
			poolLeases["job:"+jobID] = machineID
		}
	}
}

// RestoreUsage accounts for existing remote work before any new placement.
// Existing work must be counted even if it already fills the pool's limit.
func (manager *Manager) RestoreUsage(project domain.Project, ownerID, machineID string) error {
	candidates, err := manager.projectCandidates(project)
	if err != nil {
		return err
	}
	for _, candidate := range candidates {
		if candidate.id != machineID {
			continue
		}
		manager.mutex.Lock()
		defer manager.mutex.Unlock()
		if candidate.pool != nil {
			if manager.leases[candidate.pool.ID] == nil {
				manager.leases[candidate.pool.ID] = make(map[string]string)
			}
			manager.leases[candidate.pool.ID][ownerID] = machineID
		}
		return nil
	}
	return errors.New("original machine is no longer assigned to the project")
}

func (manager *Manager) Connect(
	ctx context.Context,
	project domain.Project,
	ownerID string,
	preferredMachine string,
	excludedMachines map[string]bool,
) (*Connection, domain.Machine, error) {
	return manager.connectProject(ctx, project, ownerID, preferredMachine, excludedMachines, false)
}

// ConnectVMFallback preserves built-in MicroVM isolation when replacing a
// connection whose VM could not be prepared on its host filesystem.
func (manager *Manager) ConnectVMFallback(
	ctx context.Context, project domain.Project, ownerID, preferredMachine string, excludedMachines map[string]bool,
) (*Connection, domain.Machine, error) {
	return manager.connectProject(ctx, project, ownerID, preferredMachine, excludedMachines, true)
}

// PoolUnavailableError describes the portion of a pool actually checked in a
// bounded attempt. Keep the underlying errors for retry and trust decisions.
type PoolUnavailableError struct {
	PoolID     string
	Candidates int
	Checked    int
	Occupied   int
	Reserved   int
	failures   []error
}

func (failure *PoolUnavailableError) Error() string {
	message := fmt.Sprintf("no available machine in pool %s (%d/%d checked, %d occupied, %d reserved)",
		failure.PoolID, failure.Checked, failure.Candidates, failure.Occupied, failure.Reserved)
	if len(failure.failures) > 0 {
		message += ": " + failure.failures[0].Error()
	}
	return message
}

func (failure *PoolUnavailableError) Unwrap() []error {
	return failure.failures
}

func (manager *Manager) connectProject(
	ctx context.Context,
	project domain.Project,
	ownerID string,
	preferredMachine string,
	excludedMachines map[string]bool,
	managedOnly bool,
) (*Connection, domain.Machine, error) {
	candidates, err := manager.projectCandidates(project)
	if err != nil {
		return nil, domain.Machine{}, err
	}
	if managedOnly {
		eligible := candidates[:0]
		for _, candidate := range candidates {
			if candidate.pool == nil {
				continue
			}
			machine, err := manager.candidateConfiguration(candidate)
			if err != nil {
				return nil, domain.Machine{}, err
			}
			if BuiltInMicroVMTarget(machine) {
				eligible = append(eligible, candidate)
			}
		}
		candidates = eligible
	}

	candidates = slices.DeleteFunc(candidates, func(candidate machineCandidate) bool {
		return excludedMachines[candidate.id]
	})
	return manager.connectCandidates(ctx, candidates, ownerID, preferredMachine, managedOnly)
}

func (manager *Manager) connectCandidates(ctx context.Context, candidates []machineCandidate, ownerID, preferredMachine string, managedOnly bool) (*Connection, domain.Machine, error) {
	var unavailable *PoolUnavailableError
	if len(candidates) > 0 && candidates[0].pool != nil {
		poolID := candidates[0].pool.ID
		unavailable = &PoolUnavailableError{PoolID: poolID, Candidates: len(candidates)}
		candidates = manager.resumePoolSearch(candidates, poolID)
	}
	preferCandidate(candidates, preferredMachine)

	manager.Release(ownerID)
	failures := []error{}
	// Give the preferred connection its usual chance first. Then screen small
	// batches of direct pool routes so blackholed TCP ports do not serially
	// consume the entire connection budget before a reachable host is tried.
	const probeBatchSize = 8
	probeEnd := 1
	var unreachable map[string]error
	for index, candidate := range candidates {
		if candidate.pool != nil && index >= probeEnd && ctx.Err() == nil {
			probeEnd = min(index+probeBatchSize, len(candidates))
			unreachable = probeDirectPoolRoutes(ctx, candidates[index:probeEnd])
		}
		if err := ctx.Err(); err != nil {
			failures = append(failures, err)
			if unavailable != nil && errors.Is(err, context.DeadlineExceeded) {
				manager.rememberPoolSearch(unavailable.PoolID, candidate.id)
			}
			break
		}
		if unavailable != nil {
			unavailable.Checked++
		}
		if err := unreachable[candidate.id]; err != nil {
			failures = append(failures, fmt.Errorf("%s: %w", candidate.id, err))
			continue
		}

		if candidate.pool != nil && !manager.reserve(*candidate.pool, ownerID, candidate.id) {
			unavailable.Reserved++
			continue
		}

		attempt := ctx
		cancel := func() {}
		if candidate.pool != nil {
			// The SSH handshake, daemon attach and availability check belong
			// to this candidate's budget, even when its TCP port responds.
			attempt, cancel = context.WithTimeout(ctx, 35*time.Second)
		}
		connection, machine, err := manager.connectCandidate(attempt, candidate)
		if err == nil && managedOnly {
			if _, err = sandboxLevel(attempt, connection, machine); err != nil {
				connection.Close()
			}
		}
		cancel()
		if err == nil {
			return connection, machine, nil
		}

		manager.Release(ownerID)
		var identityError *HostKeyError
		var poolIdentityError *PoolHostKeyError
		if errors.As(err, &identityError) || errors.As(err, &poolIdentityError) {
			// An unknown identity needs an explicit trust decision, not a silent retry
			// against another host that could hide a changed or intercepted connection.
			return nil, domain.Machine{}, err
		}

		var occupied *MachineOccupiedError
		if unavailable != nil && errors.As(err, &occupied) {
			unavailable.Occupied++
		}
		failures = append(failures, fmt.Errorf("%s: %w", candidate.id, err))
	}

	if unavailable != nil {
		unavailable.failures = failures
		return nil, domain.Machine{}, unavailable
	}
	if len(failures) == 0 {
		return nil, domain.Machine{}, errors.New("no available machine: all assigned machines are excluded or reserved")
	}
	return nil, domain.Machine{}, fmt.Errorf("no available machine: %w", errors.Join(failures...))
}

func (manager *Manager) resumePoolSearch(candidates []machineCandidate, poolID string) []machineCandidate {
	manager.mutex.Lock()
	next := manager.poolSearchNext[poolID]
	manager.mutex.Unlock()
	for index, candidate := range candidates {
		if index > 0 && candidate.id == next {
			return slices.Concat(candidates[index:], candidates[:index])
		}
	}
	return candidates
}

func (manager *Manager) rememberPoolSearch(poolID, candidateID string) {
	manager.mutex.Lock()
	defer manager.mutex.Unlock()
	manager.poolSearchNext[poolID] = candidateID
}

func BuiltInMicroVMTarget(machine domain.Machine) bool {
	return machine.MicroVMCommand == "" && (machine.Sandbox == SandboxAutomatic ||
		machine.Sandbox == SandboxMicroVM || GPUEnabled(machine) || len(machine.Storage) > 0)
}

// Only screen TCP reachability. SSH authentication, host keys, leases and
// availability are still checked in preference order on the normal path.
func probeDirectPoolRoutes(ctx context.Context, candidates []machineCandidate) map[string]error {
	ctx, cancel := context.WithTimeout(ctx, 3*time.Second)
	defer cancel()

	dialer := net.Dialer{}
	var workers sync.WaitGroup
	var mutex sync.Mutex
	failed := make(map[string]error)
	for _, candidate := range candidates {
		if candidate.configured == nil || len(candidate.configured.Jumps) != 0 {
			continue
		}
		workers.Go(func() {
			machine := WithMachineDefaults(*candidate.configured)
			address := net.JoinHostPort(machine.Host, strconv.Itoa(machine.Port))
			connection, err := dialer.DialContext(ctx, "tcp", address)
			if err == nil {
				_ = connection.Close()
				return
			}
			mutex.Lock()
			failed[candidate.id] = err
			mutex.Unlock()
		})
	}
	workers.Wait()
	return failed
}

func poolCandidates(pool domain.Pool) []machineCandidate {
	candidates := make([]machineCandidate, 0, len(pool.Machines))
	for i := range pool.Machines {
		member := &pool.Machines[i]
		if !member.JumpHostOnly {
			candidates = append(candidates, machineCandidate{id: pool.ID + "/" + member.ID, pool: &pool, configured: member})
		}
	}
	return candidates
}

func (manager *Manager) projectCandidates(project domain.Project) ([]machineCandidate, error) {
	if len(project.MachineIDs)+len(project.PoolIDs) != 1 {
		return nil, errors.New("select exactly one remote machine or exactly one pool for the project")
	}
	candidates := make([]machineCandidate, 0, len(project.MachineIDs))

	for _, machineID := range project.MachineIDs {
		if err := manager.Connector.RequireWorkTarget(machineID); err != nil {
			return nil, err
		}
		candidates = append(candidates, machineCandidate{id: machineID})
	}

	for _, poolID := range project.PoolIDs {
		var pool domain.Pool
		if err := manager.Connector.Store.Load("pool", poolID, &pool); err != nil {
			return nil, err
		}
		if pool.OwnerID != "" && pool.OwnerID != project.Owner() {
			return nil, errors.New("pool is not available in this project")
		}

		if err := validateStableWorkspace(project, pool); err != nil {
			return nil, err
		}

		candidates = poolCandidates(pool)
	}

	shared, err := manager.Connector.Store.HasRecipients(project.ID, true)
	if err != nil {
		return nil, err
	}
	if project.Owner() != domain.InitialUserID || shared {
		return manager.isolatedProjectCandidates(project, candidates)
	}

	return candidates, nil
}

func (manager *Manager) isolatedProjectCandidates(project domain.Project, candidates []machineCandidate) ([]machineCandidate, error) {
	if !project.ManagedWorkspace {
		return nil, errors.New("remote execution for a shared or personal project needs a managed workspace")
	}

	eligible := candidates[:0]
	for _, candidate := range candidates {
		machine, err := manager.Connector.Machine(candidate.id)
		if err != nil {
			return nil, err
		}

		// The legacy bubblewrap mode can read the host filesystem.
		if machine.MicroVMCommand == "" &&
			(machine.Sandbox == SandboxAutomatic || machine.Sandbox == SandboxMicroVM) {
			eligible = append(eligible, candidate)
		}
	}

	if len(eligible) == 0 {
		return nil, errors.New("no managed MicroVM target is configured for this project")
	}

	return eligible, nil
}

func validateStableWorkspace(project domain.Project, pool domain.Pool) error {
	if project.ManagedWorkspace || project.Directory == "" {
		return nil
	}

	if pool.SharedHome || pool.WorkspaceRoot == "" {
		return nil
	}

	stableDirectory := path.Clean(pool.WorkspaceRoot)
	if project.Directory == stableDirectory {
		return nil
	}

	if !strings.HasPrefix(project.Directory, stableDirectory+"/") {
		return errors.New("project must be inside pool workspace_root")
	}

	return nil
}

func preferCandidate(candidates []machineCandidate, preferredID string) {
	for index, candidate := range candidates {
		if candidate.id == preferredID {
			copy(candidates[1:index+1], candidates[:index])
			candidates[0] = candidate
			return
		}
	}
}

func (manager *Manager) connectCandidate(ctx context.Context, candidate machineCandidate) (*Connection, domain.Machine, error) {
	machine, err := manager.Connector.Machine(candidate.id)
	if err != nil {
		return nil, machine, err
	}

	connection, err := manager.Connector.Dial(ctx, candidate.id)
	if err != nil {
		return nil, machine, err
	}

	probeContext, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()

	if err := CheckAvailability(probeContext, connection, machine); err != nil {
		connection.Close()
		return nil, machine, err
	}

	return connection, machine, nil
}

//go:embed scripts/availability.py
var availabilityScript string

type MachineOccupiedError struct {
	User string
}

func (failure *MachineOccupiedError) Error() string {
	return fmt.Sprintf("machine in use by %s", failure.User)
}

func CheckAvailability(ctx context.Context, connection *Connection, machine domain.Machine) error {
	if !machine.SingleUser {
		return nil
	}

	command := "if command -v python3 >/dev/null 2>&1; then " +
		ExecPythonCommand(availabilityScript, machine.User) + "; fi\n" +
		"sessions=$(who) || exit $?\n" +
		"printf '\\nZENTRALE_OCCUPANCY:'; printf '%s\\n' \"$sessions\" | awk 'NF { printf \" %s\", $1 } END { print \"\" }'"
	output, err := Run(ctx, connection, command)
	if err != nil {
		return err
	}

	// The command runner combines stdout and stderr. Parse the result record
	// so that shell startup diagnostics cannot be mistaken for login names.
	for line := range strings.SplitSeq(output, "\n") {
		users, found := strings.CutPrefix(line, "ZENTRALE_OCCUPANCY:")
		if !found {
			continue
		}
		for _, username := range strings.Fields(users) {
			if username != machine.User {
				return &MachineOccupiedError{User: username}
			}
		}
		return nil
	}
	return errors.New("machine occupancy check did not return a result")
}
