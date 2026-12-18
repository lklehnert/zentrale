package agent

import (
	"crypto/ed25519"
	"crypto/rand"
	"database/sql"
	"errors"
	"strings"
	"testing"

	"golang.org/x/crypto/ssh"
)

func TestAgentSSHHostTrustLearnsAfterAuthentication(t *testing.T) {
	engine, record := testEngine(t, nil)
	const host = "benchmark.example"
	makeHostKey := func() ssh.PublicKey {
		t.Helper()
		pub, _, err := ed25519.GenerateKey(rand.Reader)
		if err != nil {
			t.Fatal(err)
		}
		key, err := ssh.NewPublicKey(pub)
		if err != nil {
			t.Fatal(err)
		}
		return key
	}
	key := makeHostKey()
	var first ssh.ClientConfig
	confirm, err := engine.agentSSHHostTrust(record.ID, host, &first)
	if err != nil || confirm == nil {
		t.Fatal("expected to connect to a new host without a prior trust entry", err)
	}
	if err := first.HostKeyCallback(host, nil, key); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.Store.AgentSSHHostKey(record.ID, host); !errors.Is(err, sql.ErrNoRows) {
		t.Fatal("unconfirmed host key was persisted", err)
	}
	if err := confirm(); err != nil {
		t.Fatal(err)
	}
	var next ssh.ClientConfig
	if confirm, err := engine.agentSSHHostTrust(record.ID, host, &next); err != nil || confirm != nil {
		t.Fatal("expected to reuse the existing host key", err)
	}
	replacement := makeHostKey()
	if next.HostKeyCallback(host, nil, key) != nil || next.HostKeyCallback(host, nil, replacement) == nil {
		t.Fatal("known host key was rejected or a replacement host key was accepted")
	}
	line, err := engine.editAgentSSHKnownHosts(record.ID, map[string]any{
		"host": host, "operation": "set", "hostKey": string(ssh.MarshalAuthorizedKey(replacement)),
	})
	if err != nil || !strings.HasPrefix(line, host+" ssh-ed25519 ") {
		t.Fatal("could not update the agent's known_hosts entry", err)
	}
	var rebuilt ssh.ClientConfig
	if _, err := engine.agentSSHHostTrust(record.ID, host, &rebuilt); err != nil {
		t.Fatal(err)
	}
	if rebuilt.HostKeyCallback(host, nil, replacement) != nil || rebuilt.HostKeyCallback(host, nil, key) == nil {
		t.Fatal("known_hosts edit did not replace the original host key")
	}
	if _, err := engine.editAgentSSHKnownHosts(record.ID, map[string]any{"host": host, "operation": "remove"}); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.Store.AgentSSHHostKey(record.ID, host); !errors.Is(err, sql.ErrNoRows) {
		t.Fatal("known_hosts entry remained after removal", err)
	}
}
