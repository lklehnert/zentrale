package agent

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/testssh"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

func TestFullMicroVMHostFallsBackBeforeStartingWork(t *testing.T) {
	for _, entryPoint := range []string{"connection", "job", "editor"} {
		t.Run(entryPoint, func(t *testing.T) {
			var peers []*testssh.Server
			t.Cleanup(func() {
				for _, peer := range peers {
					peer.Close()
				}
			})
			engine, record := testEngine(t, nil)
			var project domain.Project
			if err := engine.Store.Load("project", record.ProjectID, &project); err != nil {
				t.Fatal(err)
			}
			worker, err := engine.Remote.Connector.Machine(project.MachineIDs[0])
			if err != nil {
				t.Fatal(err)
			}
			pool := domain.Pool{
				ID: "vm-pool", MaxMachines: 2, SharedHome: true,
				WorkspaceRoot: "/srv/projects", KeyID: worker.KeyID,
			}
			var fullAttempts, successfulAttempts atomic.Int32
			for _, id := range []string{"full", "host-only", "available"} {
				peer, err := testssh.StartWithCommandHandler(func(command string, input io.Reader, stdout, stderr io.Writer) int {
					if id == "host-only" {
						t.Errorf("placement reached a weaker sandbox: %s", id)
						return 1
					}
					plain := strings.ReplaceAll(command, `'"'"'`, `'`)
					switch {
					case strings.Contains(plain, "test -c /dev/kvm"):
						fmt.Fprintln(stdout, "microvm")
					case strings.Contains(plain, " 'prepare'"), strings.Contains(plain, " 'stage'"):
						_, _ = io.Copy(io.Discard, input)
						if id == "full" {
							fullAttempts.Add(1)
							fmt.Fprintln(stdout, `ZENTRALE_VM_STORAGE_FULL {"path":"/tmp/health.request"}`)
							return 79
						}
						if strings.Contains(plain, " 'stage'") {
							if entryPoint == "job" {
								successfulAttempts.Add(1)
							}
							fmt.Fprintln(stdout, "/var/tmp/test/requests/0123456789abcdef0123456789abcdef")
						} else {
							successfulAttempts.Add(1)
							fmt.Fprintln(stdout, `{"bootId":"replacement"}`)
						}
					case strings.Contains(plain, " 'reset'"),
						strings.Contains(plain, " 'run'") && (id == "full" || entryPoint == "job"):
						t.Errorf("unexpected VM action for %s", id)
						return 1
					case strings.Contains(plain, " 'stop'"):
						fmt.Fprintln(stdout, `{"action":"stop"}`)
					}
					return 0
				})
				if err != nil {
					t.Fatal(err)
				}
				peers = append(peers, peer)
				trustPoolTestPeer(t, engine, peer)
				sandbox := remote.SandboxAutomatic
				if id == "host-only" {
					sandbox = remote.SandboxDisabled
				}
				pool.Machines = append(pool.Machines, domain.Machine{
					ID: id, Name: id, Host: peer.Host, Port: peer.Port, User: worker.User, KeyID: worker.KeyID, Sandbox: sandbox,
				})
			}
			if err := engine.Store.Save("pool", pool.ID, "", pool); err != nil {
				t.Fatal(err)
			}
			project.MachineIDs, project.PoolIDs = nil, []string{pool.ID}
			if err := engine.Store.Save("project", project.ID, "", project); err != nil {
				t.Fatal(err)
			}

			ctx := context.Background()
			switch entryPoint {
			case "connection":
				result := engine.CheckAgentConnection(ctx, record.ID)
				if !result.Connected || result.Sandbox.MachineID != "vm-pool/available" {
					t.Fatalf("connection did not recover: %+v", result)
				}
			case "job":
				prepared, err := engine.prepareJobExecution(ctx, record, &executionRequest{Command: "echo once"})
				if err != nil {
					t.Fatal(err)
				}
				defer prepared.connection.Close()
				defer prepared.release()
				if prepared.machine.ID != "vm-pool/available" {
					t.Fatalf("job prepared on %s", prepared.machine.ID)
				}
			case "editor":
				_, err := engine.withEditorEnvironment(ctx, project.ID, record.ID, func(
					_ context.Context, _ *remote.Connection, machine domain.Machine, _ domain.Project, _ remote.EditorTarget,
				) (domain.EditorSession, error) {
					if machine.ID != "vm-pool/available" {
						t.Errorf("editor prepared on %s", machine.ID)
					}
					return domain.EditorSession{}, nil
				})
				if err != nil {
					t.Fatal(err)
				}
			}
			if fullAttempts.Load() != 1 || successfulAttempts.Load() != 1 {
				t.Fatalf("got %d full and %d successful attempts", fullAttempts.Load(), successfulAttempts.Load())
			}
		})
	}
}

func TestFedoraInstallAcceptsNamesButRejectsOptionsAndShellInput(t *testing.T) {
	command, err := fedoraInstallCommand(map[string]any{
		"packages": []any{
			"python3",
			"gcc-c++",
			"libstdc++-devel.x86_64",
		},
	})
	if err != nil || !strings.Contains(command, "'gcc-c++'") || !strings.Contains(command, "microdnf") {
		t.Fatalf("valid installation: %q %v", command, err)
	}

	for _, packages := range [][]any{
		nil,
		{
			"--installroot=/",
		},
		{
			"x; touch /tmp/host",
		},
		{
			"https://example.test/root.rpm",
		},
		{
			"local.rpm",
		},
		{
			"$(id)",
		},
		{
			42,
		},
	} {
		if _, err := fedoraInstallCommand(map[string]any{"packages": packages}); err == nil {
			t.Fatalf("accepted invalid packages: %#v", packages)
		}
	}
}

func TestPackageInstallStagesOnlyInManagedMicroVM(t *testing.T) {
	for _, managed := range []bool{true, false} {
		name := "managed"
		if !managed {
			name = "host-only"
		}

		t.Run(name, func(t *testing.T) {
			command, err := fedoraInstallCommand(map[string]any{"packages": []any{"python3"}})
			if err != nil {
				t.Fatal(err)
			}

			var staged atomic.Int32
			engine, record, project := vmExecutionTestEngine(t, nil, func(shell string, input io.Reader, stdout, stderr io.Writer) int {
				// These fixed control-plane probes do not execute the package command.
				switch {
				case strings.Contains(shell, "for required in mkdir chmod python3"):
					return 0
				case managed && strings.Contains(shell, "test -c /dev/kvm"):
					fmt.Fprintln(stdout, "microvm")
					return 0
				}

				if !managed || !strings.Contains(strings.ReplaceAll(shell, `'"'"'`, `'`), " 'stage'") {
					t.Errorf("package preparation attempted non-stage SSH execution: %.260s", shell)
					return 1
				}

				var payload struct {
					Execution struct {
						Command        string
						GuestRoot      bool
						Network        bool
						TaskWorktreeID string
					}
				}
				if err := json.NewDecoder(input).Decode(&payload); err != nil {
					t.Errorf("decode stage request: %v", err)
					return 1
				}
				if !payload.Execution.GuestRoot || !payload.Execution.Network || payload.Execution.Command != command || payload.Execution.TaskWorktreeID != "" {
					t.Errorf("unexpected package stage: %+v", payload.Execution)
				}

				staged.Add(1)
				fmt.Fprintln(stdout, "/var/tmp/test/requests/0123456789abcdef0123456789abcdef")
				return 0
			})

			if !managed {
				machine, err := engine.Remote.Connector.Machine(project.MachineIDs[0])
				if err != nil {
					t.Fatal(err)
				}
				machine.Sandbox = remote.SandboxDisabled
				if err := engine.Store.Save("machine", machine.ID, "", machine); err != nil {
					t.Fatal(err)
				}
			}

			record.TaskWorktreeID = "task"
			prepared, err := engine.prepareJobExecution(context.Background(), record, &executionRequest{
				Command: command, GuestRoot: true, Network: true,
			})
			if prepared != nil {
				defer prepared.release()
				defer prepared.connection.Close()
			}
			if !managed {
				if err == nil || !strings.Contains(err.Error(), "requires the managed Fedora MicroVM runner") {
					t.Fatalf("host-only installation was not rejected: %v", err)
				}
				return
			}
			if err != nil || prepared.sandbox != remote.SandboxMicroVM || staged.Load() != 1 {
				t.Fatalf("package installation not staged in the managed guest: %v (staged %d)", err, staged.Load())
			}
		})
	}
}

func TestAutomaticVMStopPreservesScopeAndDisk(t *testing.T) {
	var calls atomic.Int32
	engine, record, project := vmExecutionTestEngine(t, nil, func(command string, input io.Reader, stdout, stderr io.Writer) int {
		calls.Add(1)

		if !strings.Contains(strings.ReplaceAll(command, `'"'"'`, `'`), " 'stop'") {
			t.Error("stopping a VM invoked an action other than stop")
			return 1
		}

		var payload struct {
			Execution map[string]any `json:"execution"`
		}
		if err := json.NewDecoder(input).Decode(&payload); err != nil ||
			payload.Execution["agentId"] == "" ||
			payload.Execution["projectId"] == "" {
			t.Errorf("missing persistent VM identity: %v", err)
			return 1
		}

		fmt.Fprint(stdout, `{"stopped":true}`)

		return 0
	})

	machine, err := engine.Remote.Connector.Machine(project.MachineIDs[0])
	if err != nil {
		t.Fatal(err)
	}

	if err := engine.rememberMicroVM(record, machine, project, remote.SandboxMicroVM); err != nil {
		t.Fatal(err)
	}

	if err := engine.stopIdleVMs(context.Background(), record); err != nil {
		t.Fatal(err)
	}

	var retained domain.Agent
	records, err := engine.listAll("microvm", &record.ProjectID)
	if err != nil ||
		len(records) != 1 ||
		engine.Store.Load("agent", record.ID, &retained) != nil ||
		retained.Status != record.Status ||
		calls.Load() != 1 {
		t.Fatalf(
			"stop removed persistent resources or prepared a new VM: records=%v calls=%d err=%v",
			records,
			calls.Load(),
			err,
		)
	}
}

func TestMicroVMActionsRequireApprovalAndPackagesRequireNetwork(t *testing.T) {
	var remoteCalls, approvals atomic.Int32
	engine, record, _ := vmExecutionTestEngine(t, providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		approvals.Add(1)
		return providers.Result{
			Text:       `{"allowed":false,"reason":"test denial","blanket":false}`,
			UsageKnown: true,
		}, nil
	}), func(_ string, _ io.Reader, _, _ io.Writer) int {
		remoteCalls.Add(1)
		return 0
	})

	call := func(action string, network bool) providers.Call {
		return providers.Call{
			Name: "harness",
			Arguments: map[string]any{
				"action":        action,
				"arguments":     `{"packages":["python3"],"timeout_ms":120000}`,
				"network":       network,
				"justification": "test guest administration",
			},
		}
	}
	if _, err := engine.dispatch(context.Background(), record, call("packages_install", false)); err == nil ||
		!strings.Contains(err.Error(), "network=true") {
		t.Fatalf("installation without network grant: %v", err)
	}

	if approvals.Load() != 0 || remoteCalls.Load() != 0 {
		t.Fatal("missing network grant reached approval or remote execution")
	}

	for _, action := range []string{"packages_install", "microvm_info"} {
		if _, err := engine.dispatch(context.Background(), record, call(action, true)); err == nil ||
			!strings.Contains(err.Error(), "test denial") {
			t.Fatalf("%s bypassed approval: %v", action, err)
		}
	}

	if approvals.Load() != 2 || remoteCalls.Load() != 0 {
		t.Fatalf("denied actions reached the SSH host: approvals=%d remote=%d", approvals.Load(), remoteCalls.Load())
	}
}

func TestAgentMicroVMStartupFailureBlocksInference(t *testing.T) {
	var providerCalls atomic.Int32
	engine, record, _ := vmExecutionTestEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		providerCalls.Add(1)
		return providers.Result{}, nil
	}), func(command string, input io.Reader, stdout, stderr io.Writer) int {
		if strings.Contains(command, "test -c /dev/kvm") {
			fmt.Fprintln(stdout, "microvm")
		} else if strings.Contains(command, "<zentrale-microvm>") {
			io.Copy(io.Discard, input)
			fmt.Fprintln(stderr, "Fedora guest disk cannot be mounted; reset required")

			return 1
		}

		return 0
	})
	if err := engine.Prompt(record.ID, "work in the guest"); err != nil {
		t.Fatal(err)
	}

	if final := waitForAgent(t, engine, record.ID); final.Status != "error" ||
		!strings.Contains(final.Error, "guest disk cannot be mounted") {
		t.Fatal(final)
	}

	messages, err := engine.loadHistory(record.ID)
	if err != nil || len(messages) != 1 || providerCalls.Load() != 0 {
		t.Fatalf(
			"broken guest consumed prompt or called provider: messages=%v provider=%d err=%v",
			messages,
			providerCalls.Load(),
			err,
		)
	}
}
