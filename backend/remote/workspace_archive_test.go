package remote

import (
	"crypto/ed25519"
	"crypto/rand"
	"encoding/json"
	"errors"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/testssh"
	"golang.org/x/crypto/ssh"
)

func TestArchiveRetirementRemovesOnlyReceiptOwnedWorkspace(t *testing.T) {
	connector, _ := daemonTestConnector(t)
	connection, err := connector.Dial(t.Context(), "daemon-host")
	if err != nil {
		t.Fatal(err)
	}
	defer connection.Close()

	const project, token = "archive-fixture", "fixture-token"
	root := t.TempDir()
	workspace := filepath.Join(root, "project-"+project)
	metadata := filepath.Join(root, ".zentrale-workspaces")
	for _, directory := range []string{workspace, metadata} {
		if err := os.Mkdir(directory, 0700); err != nil {
			t.Fatal(err)
		}
	}

	marker := filepath.Join(metadata, "project-"+project+".json")
	neighbor := filepath.Join(root, "independent-data")
	file := filepath.Join(workspace, "checkout")
	for path, content := range map[string]string{marker: `{"token":"fixture-token"}`, neighbor: "retain", file: "fixture"} {
		if err := os.WriteFile(path, []byte(content), 0600); err != nil {
			t.Fatal(err)
		}
	}

	run := func(operation, receipt string) error {
		_, err := MoveDirectoryState(t.Context(), connection, operation, project, workspace, receipt, "archive")
		return err
	}
	if err := run("check-owned", token); err != nil {
		t.Fatalf("owned workspace failed preflight: %v", err)
	}
	if err := run("archive-remove", "wrong-receipt"); err == nil {
		t.Fatal("retired a workspace without its ownership receipt")
	}
	if data, err := os.ReadFile(file); err != nil || string(data) != "fixture" {
		t.Fatalf("preflight or invalid cleanup changed the workspace: %q (%v)", data, err)
	}

	for attempt := 1; attempt <= 2; attempt++ {
		if err := run("archive-remove", token); err != nil {
			t.Fatalf("cleanup attempt %d: %v", attempt, err)
		}
	}
	for _, path := range []string{workspace, marker} {
		if _, err := os.Stat(path); !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("workspace or receipt remained: %s (%v)", path, err)
		}
	}
	if data, err := os.ReadFile(neighbor); err != nil || string(data) != "retain" {
		t.Fatalf("cleanup changed independent data: %q (%v)", data, err)
	}
}

func TestArchiveGitCommandRequiresCleanPublishedTrees(t *testing.T) {
	root := t.TempDir()
	repository := filepath.Join(root, "nested")
	if err := os.Mkdir(repository, 0700); err != nil {
		t.Fatal(err)
	}
	git := func(args ...string) {
		t.Helper()
		command := exec.CommandContext(t.Context(), "git", args...)
		command.Dir = repository
		if output, err := command.CombinedOutput(); err != nil {
			t.Fatalf("git %v: %s (%v)", args, output, err)
		}
	}
	check := func(want string) {
		t.Helper()
		command := exec.CommandContext(t.Context(), "sh", "-c", ArchiveGitCommand())
		command.Dir = root
		output, err := command.CombinedOutput()
		if want == "" && err != nil || want != "" && (err == nil || !strings.Contains(string(output), want)) {
			t.Fatalf("archive check got %q (%v), wanted %q", output, err, want)
		}
	}

	check("")
	git("init", "--initial-branch=main")
	git("-c", "user.name=Test", "-c", "user.email=test@example.org", "commit", "--allow-empty", "-m", "Initial")
	check("Push local commits")
	git("update-ref", "refs/remotes/origin/main", "HEAD")
	check("")

	if err := os.WriteFile(filepath.Join(repository, "untracked.txt"), []byte("draft"), 0600); err != nil {
		t.Fatal(err)
	}
	check("Commit or discard local changes")
}

func TestArchiveChecksEachReceiptInAnIndependentMicroVM(t *testing.T) {
	const project = "archive-fixture"
	const invocation = "/tmp/archive-fixture/requests/0123456789abcdef0123456789abcdef"
	directories := []string{"/work/project-" + project, "/shared/project-" + project}
	conn := &Connection{installationID: "0123456789abcdef0123456789abcdef"}
	machine := domain.Machine{
		Sandbox: SandboxMicroVM, Properties: []string{"GPU"},
		Storage:       []domain.StorageVolume{{ID: "shared", Path: "/shared"}},
		StorageMounts: []domain.StorageMount{{ID: "shared", HostPath: directories[1], GuestPath: "/mnt/zentrale-storage/shared"}},
	}
	inspectionMachine := domain.Machine{Sandbox: SandboxMicroVM}
	var mutex sync.Mutex
	steps := []string{}
	scopes := map[string]string{}
	readScope := func(input io.Reader, stage bool) bool {
		var payload struct {
			Execution struct {
				ProjectID          string                `json:"projectId"`
				AgentID            string                `json:"agentId"`
				Workspace          string                `json:"workspace"`
				TemporaryDirectory string                `json:"temporaryDirectory"`
				Storage            []domain.StorageMount `json:"storage"`
				Network            bool                  `json:"network"`
				Command            string                `json:"command"`
			} `json:"execution"`
		}
		if err := json.NewDecoder(input).Decode(&payload); err != nil {
			t.Error(err)
			return false
		}
		e := payload.Execution
		if !strings.HasPrefix(e.ProjectID, "archive-verify-") || !ValidID(e.AgentID) ||
			e.AgentID != EditorScopeID(e.ProjectID, "") || e.TemporaryDirectory != conn.ProjectTemporaryDirectory(e.ProjectID) ||
			e.Network || len(e.Storage) > 0 || e.Command != ArchiveGitCommand() {
			t.Error("archive preflight did not scope the isolated Git check")
			return false
		}
		if stage {
			scopes[e.Workspace] = e.ProjectID
		} else if scopes[e.Workspace] != e.ProjectID {
			t.Error("archive cleanup targeted a different scope")
			return false
		}
		return true
	}
	peer, err := testssh.StartWithCommandHandler(func(command string, input io.Reader, output, diagnostic io.Writer) int {
		mutex.Lock()
		defer mutex.Unlock()
		switch {
		case command == shellCommand(microVMCommand("ensure", inspectionMachine)):
			steps = append(steps, "ensure")
		case command == shellCommand(microVMCommand("stage", inspectionMachine)):
			steps = append(steps, "stage")
			if !readScope(input, true) {
				return 1
			}
			io.WriteString(output, invocation)
		case command == shellCommand("exec "+microVMCommand("run", inspectionMachine)+" "+Quote(invocation)):
			steps = append(steps, "check")
			if len(scopes) == 2 {
				io.WriteString(diagnostic, "Push local commits in nested before archiving")
				return 1
			}
		case command == shellCommand(microVMCommand("remove", inspectionMachine)):
			steps = append(steps, "remove")
			if !readScope(input, false) {
				return 1
			}
			io.WriteString(output, `{"action":"remove","projectFilesPreserved":true}`)
		case strings.Contains(command, "The old VM has not been removed"):
			steps = append(steps, "retire")
		case strings.Contains(command, "'remove-scratch'"):
			steps = append(steps, "scratch")
		default:
			t.Error("unexpected archive command")
			return 1
		}
		return 0
	})
	if err != nil {
		t.Fatal(err)
	}
	defer peer.Close()
	_, private, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	signer, err := ssh.NewSignerFromKey(private)
	if err != nil {
		t.Fatal(err)
	}
	conn.Client, err = ssh.Dial("tcp", net.JoinHostPort(peer.Host, strconv.Itoa(peer.Port)), &ssh.ClientConfig{
		User: "test", Auth: []ssh.AuthMethod{ssh.PublicKeys(signer)}, HostKeyCallback: ssh.InsecureIgnoreHostKey(), Timeout: 5 * time.Second,
	})
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Client.Close()

	if err := VerifyArchiveGit(t.Context(), conn, machine, project, directories[0]); err != nil {
		t.Fatalf("workspace verification failed: %v", err)
	}
	if err := VerifyArchiveGit(t.Context(), conn, machine, project, directories[1]); err == nil || !strings.Contains(err.Error(), "Push local commits") {
		t.Fatalf("storage verification hid the Git failure: %v", err)
	}
	mutex.Lock()
	defer mutex.Unlock()
	want := []string{"stage", "check", "remove", "retire", "scratch"}
	if scopes[directories[0]] == scopes[directories[1]] || !reflect.DeepEqual(steps, append(want, want...)) {
		t.Fatalf("archive checks reused a VM identity or skipped cleanup: %v", steps)
	}
}
