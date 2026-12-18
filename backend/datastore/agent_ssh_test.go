package datastore

import (
	"bytes"
	"database/sql"
	"errors"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"golang.org/x/crypto/ssh"
)

func TestAgentSSHKeysAreStableAndScoped(t *testing.T) {
	store, err := Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	project := domain.Project{ID: "project"}
	if err := store.Save("project", project.ID, "", project); err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"agent-a", "agent-b"} {
		if err := store.Save("agent", id, project.ID, domain.Agent{ID: id, ProjectID: project.ID}); err != nil {
			t.Fatal(err)
		}
	}
	keys := make(chan []byte, 2)
	for range 2 {
		go func() {
			key, err := store.AgentSSHKey("agent-a", false, true)
			if err != nil {
				t.Error(err)
			}
			keys <- key
		}()
	}
	first, repeated := <-keys, <-keys
	second, err := store.AgentSSHKey("agent-b", false, true)
	if err != nil || !bytes.Equal(first, repeated) || bytes.Equal(first, second) {
		t.Fatal("agent SSH key ownership or stability failure", err)
	}
	signer, err := ssh.ParsePrivateKey(first)
	if err != nil || signer.PublicKey().Type() != ssh.KeyAlgoMLDSA44Ed25519 {
		t.Fatal("unexpected default agent SSH identity", err)
	}
	if _, err := store.AgentSSHKey("agent-a", true, false); !errors.Is(err, sql.ErrNoRows) {
		t.Fatal("agent got a compatibility key without requesting one", err)
	}
	if err := store.Save("agent_ssh_target", "agent-a/old@legacy.example", "agent-a", map[string]string{"hostKey": "manual-key"}); err != nil {
		t.Fatal(err)
	}
	if pin, err := store.AgentSSHHostKey("agent-a", "legacy.example"); err != nil || pin != "manual-key" {
		t.Fatal("previously trusted host key was lost", err)
	}
	const host = "benchmark.example"
	if pin, err := store.RememberAgentSSHHostKey("agent-a", host, "first-key"); err != nil || pin != "first-key" {
		t.Fatal("agent SSH host key was not saved", err)
	}
	if pin, err := store.RememberAgentSSHHostKey("agent-a", host, "changed-key"); err != nil || pin != "first-key" {
		t.Fatal("automatic host key tracking overwrote an existing pin", err)
	}
	if _, err := store.AgentSSHHostKey("agent-b", host); !errors.Is(err, sql.ErrNoRows) {
		t.Fatal("SSH host key leaked to a sibling agent", err)
	}
	if err := store.BeginAgentDeletion([]string{"agent-a"}, nil); err != nil {
		t.Fatal(err)
	}
	if err := store.PurgeDeletedAgent(t.Context(), "agent-a"); err != nil {
		t.Fatal(err)
	}
	if _, err := store.AgentSSHKey("agent-a", false, true); !errors.Is(err, sql.ErrNoRows) {
		t.Fatal("removed agent retained its identity", err)
	}
	if _, err := store.AgentSSHHostKey("agent-a", host); !errors.Is(err, sql.ErrNoRows) {
		t.Fatal("removed agent retained its SSH host key", err)
	}
}
