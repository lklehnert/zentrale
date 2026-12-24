package codexproxy

import (
	"context"
	"errors"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"testing"
	"time"

	"golang.org/x/sys/unix"
)

// The production server always uses a Unix socket. The worker sees only
// the Codex state subdirectory of the volume, mounted at the same path.
const WorkerSocketEnv = "ZENTRALE_CODEX_SOCKET"

func socketDirectory() string {
	if socket := os.Getenv(WorkerSocketEnv); socket != "" {
		return filepath.Dir(socket)
	}
	return os.TempDir() // native integration tests
}

func bridgeDirectory(root string, temporary bool) string {
	if temporary && os.Getenv(WorkerSocketEnv) != "" {
		return "/private-ipc"
	}
	return root
}

var browserFixture bool // set only by the native_test_ssh build

// Only the test harness can use a local test worker. Deployed binaries
// always require the configured Unix socket, even for history operations.
var ErrWorkerUnavailable = errors.New("isolated Codex worker unavailable")

func dialWorker(ctx context.Context) (*net.UnixConn, error) {
	socket := os.Getenv(WorkerSocketEnv)
	if socket != "" {
		if !filepath.IsAbs(socket) {
			return nil, errors.New("invalid Codex worker socket")
		}
		c, err := (&net.Dialer{Timeout: 5 * time.Second}).DialContext(ctx, "unix", socket)
		if err != nil {
			if errors.Is(err, unix.ENOENT) || errors.Is(err, unix.ECONNREFUSED) {
				return nil, fmt.Errorf("%w: %w", ErrWorkerUnavailable, err)
			}
			return nil, fmt.Errorf("isolated Codex worker unavailable: %w", err)
		}
		return c.(*net.UnixConn), nil
	}
	if !browserFixture && !(testing.Testing() && os.Getenv("ZENTRALE_CODEX_INTEGRATION") == "1") {
		return nil, errors.New("isolated Codex worker is not configured")
	}
	pair, err := unix.Socketpair(unix.AF_UNIX, unix.SOCK_STREAM|unix.SOCK_CLOEXEC, 0)
	if err != nil {
		return nil, err
	}
	client, server := os.NewFile(uintptr(pair[0]), "client"), os.NewFile(uintptr(pair[1]), "server")
	defer client.Close()
	defer server.Close()
	a, err := net.FileConn(client)
	if err != nil {
		return nil, err
	}

	_, source, _, _ := runtime.Caller(0)
	fixture := filepath.Join(filepath.Dir(source), "../agent/codex-worker-fixture")
	worker := exec.Command(fixture, "fixture")
	worker.ExtraFiles = []*os.File{server}
	worker.Stderr = os.Stderr
	worker.Env = []string{"PATH=" + os.Getenv("PATH"), "TMPDIR=" + os.TempDir(), "ZENTRALE_CODEX_BINARY=" + os.Getenv("ZENTRALE_CODEX_BINARY")}
	if err := worker.Start(); err != nil {
		a.Close()
		return nil, err
	}
	go func() { _ = worker.Wait() }()
	return a.(*net.UnixConn), nil
}
