package codexproxy

import (
	"bufio"
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/ramdir"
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

func checkNetwork() error {
	interfaces, err := net.Interfaces()
	if err != nil {
		return err
	}
	if len(interfaces) != 1 || interfaces[0].Flags&net.FlagLoopback == 0 || interfaces[0].Flags&net.FlagUp == 0 {
		return errors.New("Codex worker requires a network namespace with only loopback (network_mode: none)")
	}
	return nil
}

// RunWorker owns the control socket for the lifetime of the isolated container.
// A nonblocking lock prevents a second worker from unlinking a live socket.
func RunWorker(ctx context.Context) error {
	socket := os.Getenv(WorkerSocketEnv)
	if !filepath.IsAbs(socket) {
		return errors.New("Codex worker requires an absolute socket path")
	}
	if err := checkNetwork(); err != nil {
		return err
	}
	if err := checkVersion(ctx, codexBinary()); err != nil {
		return err
	}
	root, err := os.Open(filepath.Dir(socket))
	if err != nil {
		return err
	}
	defer root.Close()
	if err := unix.Flock(int(root.Fd()), unix.LOCK_EX|unix.LOCK_NB); err != nil {
		return fmt.Errorf("lock Codex worker directory: %w", err)
	}
	if info, err := os.Lstat(socket); err == nil && info.Mode()&os.ModeSocket != 0 {
		if err := os.Remove(socket); err != nil {
			return err
		}
	}
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: socket, Net: "unix"})
	if err != nil {
		return err
	}
	defer listener.Close()
	stop := context.AfterFunc(ctx, func() { _ = listener.Close() })
	defer stop()
	for {
		c, err := listener.AcceptUnix()
		if err != nil {
			if ctx.Err() != nil {
				return nil
			}
			return err
		}
		go func() {
			defer c.Close()
			if err := checkNetwork(); err != nil {
				slog.Error("Codex worker network check failed", "error", err)
				return
			}
			if err := handleLaunch(ctx, c, root.Name()); err != nil && !errors.Is(err, io.EOF) {
				slog.Warn("Codex worker could not start session", "error", err)
			}
		}()
	}
}

// Directory names come from datastore.CodexChatDirectory. No arbitrary
// working directory, binary, command line or provider URL crosses this API.
func (s launch) validate(root string) error {
	if s.Version != launchVersion(s.Temporary) {
		return errors.New("mismatched Codex worker version")
	}
	chat := func(path string) bool {
		name := filepath.Base(path)
		_, err := hex.DecodeString(name)
		return len(name) == 64 && err == nil && filepath.Join(root, name) == path
	}
	if s.Temporary && (!s.Side || s.HistoryDirectory != "" || s.Relay != "" || s.Web != webFallback || len(s.MCPServers) > 0) {
		return errors.New("invalid private chat capabilities")
	}
	if s.Side {
		if s.Directory != "" || s.HistoryOnly || s.HistoryDirectory != "" && !chat(s.HistoryDirectory) {
			return errors.New("invalid side conversation directory")
		}
	} else if !chat(s.Directory) || s.HistoryDirectory != "" {
		return errors.New("invalid Codex directory")
	}
	if s.HistoryOnly {
		if s.Bridge != "" || s.Relay != "" || s.Token != "" || s.MCPKey != "" {
			return errors.New("unexpected history capabilities")
		}
		return nil
	}
	if s.Token == "" || filepath.Dir(s.Bridge) != bridgeDirectory(root, s.Temporary) || filepath.Clean(s.Bridge) != s.Bridge || !strings.HasPrefix(filepath.Base(s.Bridge), ".api-") {
		return errors.New("invalid model bridge")
	}
	if s.Relay != "" && (filepath.Dir(filepath.Dir(s.Relay)) != root || !strings.HasPrefix(filepath.Base(filepath.Dir(s.Relay)), ".vm-") || filepath.Base(s.Relay) != "stdio" || filepath.Clean(s.Relay) != s.Relay) {
		return errors.New("invalid VM relay")
	}
	return nil
}

func handleLaunch(ctx context.Context, c *net.UnixConn, root string) error {
	_ = c.SetReadDeadline(time.Now().Add(10 * time.Second))
	reader := bufio.NewReaderSize(c, 64<<10)
	header, err := reader.ReadSlice('\n')
	if err != nil {
		return err
	}
	var spec launch
	if json.Unmarshal(header, &spec) != nil {
		return errors.New("invalid worker launch")
	}
	if root != "" {
		if err := spec.validate(root); err != nil {
			return err
		}
	}
	_ = c.SetReadDeadline(time.Time{})
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	stop := context.AfterFunc(ctx, func() { _ = c.Close() })
	defer stop()
	if spec.Side && spec.Directory == "" {
		var tmp string
		if spec.Temporary {
			tmp, err = ramdir.New(os.TempDir())
		} else {
			tmp, err = os.MkdirTemp("", "zentrale-codex-side-")
		}
		if err != nil {
			return err
		}
		defer os.RemoveAll(tmp)
		spec.Directory = tmp
	}
	var endpoint string
	if !spec.HistoryOnly {
		endpoint, err = forwardSession(ctx, spec.Bridge)
		if err != nil {
			return err
		}
	}
	binary := codexBinary()
	env, err := spec.prepare(ctx, binary, endpoint)
	if err != nil {
		return err
	}
	// CLI overrides also cover history reads using a pre-upgrade config.
	cmd := exec.CommandContext(ctx, binary, "app-server",
		"-c", "features.plugins=false",
		"-c", "features.remote_plugin=false",
		"-c", "features.plugin_sharing=false",
		"-c", "features.skill_mcp_dependency_install=false",
		"-c", "analytics.enabled=false",
		"-c", "feedback.enabled=false",
		"-c", `otel.exporter="none"`,
		"-c", `otel.trace_exporter="none"`,
		"-c", `otel.metrics_exporter="none"`,
		"-c", "otel.log_user_prompt=false")
	cmd.Dir, cmd.Env, cmd.Stdout = spec.Directory, env, c
	cmd.WaitDelay = 5 * time.Second
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return err
	}
	if err := cmd.Start(); err != nil {
		return err
	}
	go func() {
		_, _ = io.Copy(stdin, reader)
		_ = stdin.Close()
		if spec.Temporary {
			cancel()
			return
		}
		// CloseWrite allows Codex to flush its thread store. A vanished backend
		// must not leave the App Server running indefinitely.
		select {
		case <-ctx.Done():
		case <-time.After(5 * time.Second):
			cancel()
		}
	}()
	err = cmd.Wait()
	if spec.Temporary && ctx.Err() != nil {
		return nil
	}
	return err
}

// Only this listener exists in Codex's network namespace. The destination
// is a fixed per-session Unix socket. There is no general network proxy.
func forwardSession(ctx context.Context, address string) (string, error) {
	listener, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		return "", err
	}
	context.AfterFunc(ctx, func() { _ = listener.Close() })
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			go func() {
				defer conn.Close()
				upstream, err := (&net.Dialer{}).DialContext(ctx, "unix", address)
				if err != nil {
					return
				}
				defer upstream.Close()
				stop := context.AfterFunc(ctx, func() { _ = conn.Close(); _ = upstream.Close() })
				defer stop()
				go func() { _, _ = io.Copy(upstream, conn); _ = upstream.(*net.UnixConn).CloseWrite() }()
				_, _ = io.Copy(conn, upstream)
			}()
		}
	}()
	return "http://" + listener.Addr().String(), nil
}

var browserFixture bool // set only by the native_test_ssh build

// Only the test harness can use an in-process worker. Deployed binaries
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
	if err := checkVersion(ctx, codexBinary()); err != nil {
		return nil, err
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
	b, err := net.FileConn(server)
	if err != nil {
		a.Close()
		return nil, err
	}
	go func() {
		defer b.Close()
		if err := handleLaunch(ctx, b.(*net.UnixConn), ""); err != nil {
			slog.Debug("test worker stopped", "error", err)
		}
	}()
	return a.(*net.UnixConn), nil
}
