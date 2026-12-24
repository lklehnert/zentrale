package codexproxy

import (
	"context"
	"io"
	"net"
	"os"
	"path/filepath"
)

type executorStream interface {
	io.ReadWriteCloser
	CloseWrite() error
}

// Relay exposes one already isolated VM protocol stream to Codex through a
// private Unix socket. It does not expose a TCP endpoint or start a shell.
func Relay(ctx context.Context, stream executorStream) (string, func(), error) {
	directory, err := os.MkdirTemp(socketDirectory(), ".vm-")
	if err != nil {
		return "", nil, err
	}
	address := filepath.Join(directory, "stdio")
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: address, Net: "unix"})
	if err != nil {
		_ = os.Remove(directory)
		return "", nil, err
	}
	lifetime, cancel := context.WithCancel(ctx)
	go func() {
		connection, err := listener.AcceptUnix()
		if err != nil {
			return
		}
		_ = listener.Close()
		stop := context.AfterFunc(lifetime, func() { _ = connection.Close() })
		defer stop()
		defer connection.Close()
		go func() {
			_, _ = io.Copy(stream, connection)
			_ = stream.CloseWrite()
		}()
		_, _ = io.Copy(connection, stream)
	}()
	closeRelay := func() {
		cancel()
		_ = listener.Close()
		_ = stream.Close()
		_ = os.Remove(directory)
	}
	return address, closeRelay, nil
}
