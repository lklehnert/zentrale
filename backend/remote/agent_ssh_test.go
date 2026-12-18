package remote

import (
	"context"
	"fmt"
	"io"
	"net"
	"os/exec"
	"strconv"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/internal/testssh"
	"golang.org/x/crypto/ssh"
)

func TestAgentSSHCommandThroughGuestRelay(t *testing.T) {
	key, err := ssh.GenerateCompositeKey(ssh.KeyAlgoMLDSA44Ed25519)
	if err != nil {
		t.Fatal(err)
	}
	signer, err := ssh.NewSignerFromKey(key)
	if err != nil {
		t.Fatal(err)
	}
	var authenticated, executed atomic.Int32
	peer, err := testssh.StartKeyPeer(func(cmd string, _ io.Reader, stdout, stderr io.Writer) int {
		executed.Add(1)
		fmt.Fprintln(stdout, cmd)
		fmt.Fprintln(stderr, "benchmark report")
		return 7
	}, func(public ssh.PublicKey) bool {
		authenticated.Add(1)
		return ssh.FingerprintSHA256(public) == ssh.FingerprintSHA256(signer.PublicKey())
	})
	if err != nil {
		t.Fatal(err)
	}
	defer peer.Close()
	hostKey, _, _, _, err := ssh.ParseAuthorizedKey([]byte(peer.PublicKey))
	if err != nil {
		t.Fatal(err)
	}
	run := func(hostKey ssh.PublicKey) (SSHCommandResult, error) {
		ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
		defer cancel()
		port := strconv.Itoa(peer.Port)
		// The production command runs in the MicroVM. Here its byte relay runs
		// beside a loopback-only SSH peer to exercise the protocol without KVM.
		cmd := exec.CommandContext(ctx, "/bin/sh", "-c", SSHStreamCommand(peer.Host, port))
		stdin, err := cmd.StdinPipe()
		if err != nil {
			t.Fatal(err)
		}
		stdout, err := cmd.StdoutPipe()
		if err != nil {
			t.Fatal(err)
		}
		if err := cmd.Start(); err != nil {
			t.Fatal(err)
		}
		defer cmd.Wait()
		stream := sshTestRelay{Reader: stdout, WriteCloser: stdin}
		return RunSSHCommand(ctx, stream, net.JoinHostPort(peer.Host, port), &ssh.ClientConfig{
			User: "worker", Auth: []ssh.AuthMethod{ssh.PublicKeys(signer)}, HostKeyCallback: ssh.FixedHostKey(hostKey),
		}, nil, "./benchmark")
	}
	result, err := run(hostKey)
	if err != nil || result.ExitCode != 7 || !strings.Contains(result.Output, "./benchmark\n") || !strings.Contains(result.Output, "benchmark report\n") {
		t.Fatalf("SSH result: %+v, %v", result, err)
	}
	before := authenticated.Load()
	if _, err := run(signer.PublicKey()); err == nil || authenticated.Load() != before || executed.Load() != 1 {
		t.Fatalf("unexpected peer reached authentication or command execution: %v", err)
	}
}

type sshTestRelay struct {
	io.Reader
	io.WriteCloser
}
