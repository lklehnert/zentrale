package agent

import (
	"context"
	"crypto/rand"
	"io"
	"net"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/testssh"
	"github.com/lklehnert/zentrale/remote"
	"golang.org/x/crypto/ssh"
)

func TestAgentGitUsesExistingSSHIdentityForPushAndFetch(t *testing.T) {
	environment := append(os.Environ(), "GIT_CONFIG_GLOBAL=/dev/null", "GIT_CONFIG_NOSYSTEM=1")
	shell := shellPeerWithContext(t.Context(), "/bin/sh", environment)
	engine, record, project := executionTestEngine(t, nil, shell)
	if err := os.MkdirAll(project.Directory, 0700); err != nil {
		t.Fatal(err)
	}
	git := func(args ...string) string {
		t.Helper()
		command := exec.Command("git", args...)
		command.Env = environment
		output, err := command.CombinedOutput()
		if err != nil {
			t.Fatalf("git %v: %v\n%s", args, err, output)
		}
		return strings.TrimSpace(string(output))
	}
	seed := filepath.Join(project.Directory, "seed")
	local := filepath.Join(project.Directory, "converted.git")
	peerRepo := filepath.Join(t.TempDir(), "remote.git")
	git("init", "--object-format=sha256", seed)
	data := make([]byte, 192*1024)
	if _, err := rand.Read(data); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(seed, "artifact.bin"), data, 0600); err != nil {
		t.Fatal(err)
	}
	git("-C", seed, "add", "artifact.bin")
	git("-C", seed, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", "commit", "-m", "Test transfer")
	git("clone", "--bare", seed, local)
	git("-C", local, "config", "core.sshCommand", "false")
	git("init", "--bare", "--object-format=sha256", peerRepo)
	commit := git("-C", local, "rev-parse", "HEAD")
	key, err := engine.agentSSHSigner(record.ID, true, true)
	if err != nil {
		t.Fatal(err)
	}
	owner := addTestChatUser(t, engine, "git-owner")
	chat := createTestShortChat(t, engine, owner)
	chatKey, err := engine.agentSSHSigner(chat.ID, true, true)
	if err != nil {
		t.Fatal(err)
	}
	if ssh.FingerprintSHA256(chatKey.PublicKey()) == ssh.FingerprintSHA256(key.PublicKey()) {
		t.Fatal("shared key")
	}
	peer, err := testssh.StartKeyPeer(func(command string, stdin io.Reader, stdout, stderr io.Writer) int {
		if command != "git-upload-pack "+remote.Quote(peerRepo) && command != "git-receive-pack "+remote.Quote(peerRepo) {
			t.Errorf("unexpected Git service: %q", command)
			return 1
		}
		return shell(command, stdin, stdout, stderr)
	}, func(public ssh.PublicKey) bool {
		return ssh.FingerprintSHA256(public) == ssh.FingerprintSHA256(key.PublicKey()) || ssh.FingerprintSHA256(public) == ssh.FingerprintSHA256(chatKey.PublicKey())
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(peer.Close)
	host := net.JoinHostPort(peer.Host, strconv.Itoa(peer.Port))
	repository := (&url.URL{Scheme: "ssh", User: url.User("git"), Host: host, Path: peerRepo}).String()
	connection, err := engine.Remote.Connector.Dial(t.Context(), project.MachineIDs[0])
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(connection.Close)
	tunnel := func(ctx context.Context, command string, network bool) (*remote.Process, error) {
		if isNetwork := strings.Contains(command, "socket.create_connection"); network != isNetwork {
			t.Errorf("Git client or SSH tunnel had unexpected network setting: %t", network)
		}
		return remote.StartStreamingProcess(ctx, connection, "cd "+remote.Quote(project.Directory)+" && "+command)
	}
	run := func(operation, directory string, dryRun bool, refs ...string) (string, error) {
		ctx, cancel := context.WithTimeout(t.Context(), 15*time.Second)
		defer cancel()
		return engine.runAgentGit(ctx, record, tunnel, map[string]any{
			"repository": repository, "operation": operation, "directory": directory, "refs": refs, "dryRun": dryRun,
		})
	}
	const ref = "refs/heads/minification"
	if output, err := run("push", "converted.git", true, "HEAD:"+ref); err != nil || !strings.Contains(output, "minification") {
		t.Fatalf("dry-run push: %s %v", output, err)
	}
	if refs := git("-C", peerRepo, "for-each-ref"); refs != "" {
		t.Fatalf("dry-run updated the remote: %s", refs)
	}
	if _, err := run("push", "converted.git", false, "HEAD:"+ref); err != nil {
		t.Fatal("push:", err)
	}
	if listed, err := run("ls-remote", "", false, ref); err != nil || listed != commit+"\t"+ref {
		t.Fatalf("ls-remote: %q %v", listed, err)
	}
	git("init", "--bare", "--object-format=sha256", filepath.Join(project.Directory, "fetch.git"))
	if _, err := run("fetch", "fetch.git", false, ref+":"+ref); err != nil {
		t.Fatal("fetch:", err)
	}
	if got := git("-C", filepath.Join(project.Directory, "fetch.git"), "rev-parse", ref); got != commit {
		t.Fatalf("fetch returned %s, expected %s", got, commit)
	}

	previous := record
	record = chat
	if _, err := run("ls-remote", "", false); err == nil {
		t.Fatal("used the agent key before the repository was added")
	}
	if err := engine.SetConversationRepository(owner, chat.ID, repository, false, false); err != nil {
		t.Fatal(err)
	}
	if listed, err := run("ls-remote", "", false, ref); err != nil || listed != commit+"\t"+ref {
		t.Fatalf("conversation Git: %q, %v", listed, err)
	}
	if _, err := run("push", "converted.git", true, "HEAD:"+ref); err == nil {
		t.Fatal("allowed read-only push")
	}
	if err := engine.SetConversationRepository(owner, chat.ID, repository, false, true); err != nil {
		t.Fatal(err)
	}
	if _, err := run("push", "converted.git", true, "HEAD:"+ref); err != nil {
		t.Fatal(err)
	}
	if err := engine.SetConversationRepository(owner, chat.ID, repository, true, false); err != nil {
		t.Fatal(err)
	}
	if _, err := run("ls-remote", "", false); err == nil {
		t.Fatal("used the agent key after repository removal")
	}
	record = previous

	wrongHost, err := engine.agentSSHSigner(record.ID, false, false)
	if err != nil {
		t.Fatal(err)
	}
	if err := engine.Store.SetAgentSSHHostKey(record.ID, host, strings.TrimSpace(string(ssh.MarshalAuthorizedKey(wrongHost.PublicKey())))); err != nil {
		t.Fatal(err)
	}
	if _, err := run("ls-remote", "", false); err == nil || !strings.Contains(err.Error(), "SSH host key changed") {
		t.Fatalf("changed host key accepted: %v", err)
	}
	sourceURL := (&url.URL{Scheme: "ssh", Host: host, Path: peerRepo}).String()
	source := domain.Source{ID: "read-only-source", ProjectID: project.ID, URL: sourceURL, ReadOnly: true}
	if err := engine.Store.Save("source", source.ID, project.ID, source); err != nil {
		t.Fatal(err)
	}
	if _, err := run("push", "converted.git", false, "HEAD:"+ref); err == nil || !strings.Contains(err.Error(), "read-only") {
		t.Fatalf("read-only push accepted: %v", err)
	}
}
