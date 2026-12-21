package remote

import (
	"context"
	_ "embed"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"strings"

	"golang.org/x/crypto/ssh"
)

//go:embed scripts/agent_git.py
var agentGitScript string

// AgentGitCommand runs native Git in the project VM. Git's SSH subprocess
// exchanges packets with Zentrale over the invocation's existing protocol IO.
func AgentGitCommand(directory, host, port, service, repositoryPath string, args []string) string {
	parameters, _ := json.Marshal(struct {
		Directory string
		Host      string
		Port      string
		Service   string
		Path      string
		Args      []string
	}{Directory: directory, Host: host, Port: port, Service: service, Path: repositoryPath, Args: args})
	return "exec /usr/bin/python3 -I -c " + Quote(agentGitScript) + " " + Quote(string(parameters))
}

func RunAgentGit(ctx context.Context, git *Process, stream io.ReadWriteCloser, address string, config *ssh.ClientConfig, confirmHost func() error, command string) (string, error) {
	defer git.Close()
	var started [1]byte
	if _, err := io.ReadFull(git, started[:]); err != nil {
		if exit := git.Wait(ctx); exit != nil {
			return "", exit
		}
		return "", fmt.Errorf("Git ended before starting its SSH transport: %w", err)
	}
	if started[0] != 1 {
		return "", errors.New("invalid Git transport greeting")
	}

	var diagnostics limitedOutput
	err := withSSHSession(ctx, stream, address, config, confirmHost, func(session *ssh.Session) error {
		input, err := session.StdinPipe()
		if err != nil {
			return err
		}
		session.Stdout, session.Stderr = git, &diagnostics
		if err := session.Start(command); err != nil {
			return err
		}
		inputDone := make(chan error, 1)
		go func() {
			defer input.Close()
			inputDone <- copyGitFrames(input, git)
		}()

		// Git needs the remote stdout EOF before it can finish. Sending EOF in
		// the other direction must leave stdout available for the push receipt.
		if err := errors.Join(session.Wait(), git.CloseWrite()); err != nil {
			return err
		}
		if err := git.Wait(ctx); err != nil {
			return err
		}
		select {
		case err := <-inputDone:
			return err
		case <-ctx.Done():
			return ctx.Err()
		}
	})
	output := strings.TrimSpace(git.stderr.String() + "\n" + diagnostics.String())
	if err != nil {
		return "", commandFailure(err, output)
	}
	return output, nil
}

func copyGitFrames(output io.Writer, input io.Reader) error {
	var header [4]byte
	buffer := make([]byte, 65536)
	for {
		if _, err := io.ReadFull(input, header[:]); err != nil {
			return err
		}
		size := binary.BigEndian.Uint32(header[:])
		if size == 0 {
			return nil
		}
		if size > uint32(len(buffer)) {
			return fmt.Errorf("invalid Git transport frame size %d", size)
		}
		if _, err := io.ReadFull(input, buffer[:size]); err != nil {
			return err
		}
		if _, err := output.Write(buffer[:size]); err != nil {
			return err
		}
	}
}
