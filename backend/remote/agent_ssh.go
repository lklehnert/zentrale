package remote

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"time"

	"golang.org/x/crypto/ssh"
)

// SSHStreamCommand forwards bytes from one guest process to one TCP endpoint.
// SSH authentication and host verification take place in the Go service.
func SSHStreamCommand(host, port string) string {
	return "exec /usr/bin/python3 -I -c " + Quote(`
import os
import socket
import sys
import threading

with socket.create_connection((sys.argv[1], int(sys.argv[2])), timeout=10) as connection:
    connection.settimeout(None)

    def send():
        try:
            while data := os.read(0, 65536):
                connection.sendall(data)
            connection.shutdown(socket.SHUT_WR)
        except OSError:
            pass

    threading.Thread(target=send, daemon=True).start()
    while data := connection.recv(65536):
        sys.stdout.buffer.write(data)
        sys.stdout.buffer.flush()
`) + " " + Quote(host) + " " + Quote(port)
}

type SSHCommandResult struct {
	Output   string `json:"output"`
	ExitCode int    `json:"exitCode"`
}

func RunSSHCommand(ctx context.Context, stream io.ReadWriteCloser, address string, config *ssh.ClientConfig, confirmHost func() error, command string) (SSHCommandResult, error) {
	var output limitedOutput
	err := withSSHSession(ctx, stream, address, config, confirmHost, func(session *ssh.Session) error {
		session.Stdout, session.Stderr = &output, &output
		return session.Run(command)
	})
	result := SSHCommandResult{Output: output.String()}
	var exit *ssh.ExitError
	if errors.As(err, &exit) {
		result.ExitCode = exit.ExitStatus()
		return result, nil
	}
	return result, err
}

func withSSHSession(ctx context.Context, stream io.ReadWriteCloser, address string, config *ssh.ClientConfig, confirmHost func() error, run func(*ssh.Session) error) error {
	defer stream.Close()
	socket, peer := net.Pipe()
	defer socket.Close()
	defer peer.Close()
	stop := context.AfterFunc(ctx, func() { _ = socket.Close() })
	defer stop()

	readError := make(chan error, 1)
	go func() {
		_, err := io.Copy(peer, stream)
		readError <- err
		_ = peer.Close()
	}()
	go func() { _, _ = io.Copy(stream, peer) }()

	_ = socket.SetDeadline(time.Now().Add(20 * time.Second))
	connection, channels, requests, err := ssh.NewClientConn(socket, address, config)
	if err != nil {
		select {
		case diagnostic := <-readError:
			err = errors.Join(err, diagnostic)
		default:
		}
		return fmt.Errorf("SSH handshake with %s: %w", address, err)
	}
	_ = socket.SetDeadline(time.Time{})
	client := ssh.NewClient(connection, channels, requests)
	defer client.Close()
	if confirmHost != nil {
		if err := confirmHost(); err != nil {
			return err
		}
	}
	session, err := client.NewSession()
	if err != nil {
		return err
	}
	err = run(session)
	if ctx.Err() != nil {
		return ctx.Err()
	}
	return err
}
