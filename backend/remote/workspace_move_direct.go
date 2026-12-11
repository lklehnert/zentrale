package remote

import (
	"bufio"
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/x509"
	"crypto/x509/pkix"
	_ "embed"
	"encoding/hex"
	"encoding/json"
	"encoding/pem"
	"errors"
	"fmt"
	"math/big"
	"strconv"
	"strings"
	"time"

	"golang.org/x/crypto/ssh"
)

//go:embed scripts/workspace_move_direct.py
var workspaceMoveDirectScript string

const directArchiveFailure = 76

type movePeerSettings struct {
	Mode        string `json:"mode"`
	Command     string `json:"command"`
	Certificate string `json:"certificate"`
	PrivateKey  string `json:"privateKey,omitempty"`
	Secret      string `json:"secret"`
	Host        string `json:"host,omitempty"`
	Port        int    `json:"port,omitempty"`
}

func movePeerHost(connection *Connection) string {
	if connection.store == nil {
		return ""
	}
	connector := Connector{Store: connection.store}
	machine, err := connector.Machine(connection.machineID)
	if err != nil {
		return ""
	}
	return machine.Host
}

func movePeerCredentials() (movePeerSettings, error) {
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		return movePeerSettings{}, err
	}
	secret := make([]byte, 32)
	if _, err := rand.Read(secret); err != nil {
		return movePeerSettings{}, err
	}
	now := time.Now()
	ca := &x509.Certificate{
		SerialNumber: big.NewInt(1), NotBefore: now.Add(-time.Hour), NotAfter: now.Add(time.Hour),
		Subject:               pkix.Name{CommonName: "Zentrale project transfer"},
		KeyUsage:              x509.KeyUsageDigitalSignature | x509.KeyUsageCertSign,
		BasicConstraintsValid: true, IsCA: true, ExtKeyUsage: []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth},
	}
	certificate, err := x509.CreateCertificate(rand.Reader, ca, ca, key.Public(), key)
	if err != nil {
		return movePeerSettings{}, err
	}
	privateKey, err := x509.MarshalPKCS8PrivateKey(key)
	if err != nil {
		return movePeerSettings{}, err
	}
	return movePeerSettings{
		Certificate: string(pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: certificate})),
		PrivateKey:  string(pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: privateKey})),
		Secret:      hex.EncodeToString(secret),
	}, nil
}

// The credential exists only for this transfer and is delivered over the
// existing verified SSH transports. Neither host gets the other's SSH key.
func directMoveStream(ctx context.Context, listener, client *Connection, mode, host, listenerCommand, clientCommand string) (handled bool, failure error) {
	settings, err := movePeerCredentials()
	if err != nil {
		return false, nil
	}
	settings.Mode, settings.Command = mode, listenerCommand
	server, err := startMovePeer(ctx, listener, settings)
	if err != nil {
		return false, nil
	}
	defer server.Close()
	line, err := readMovePeerReady(ctx, server)
	if err != nil {
		return false, nil
	}
	port, err := strconv.Atoi(line)
	if err != nil || !validTCPPort(port) {
		return false, nil
	}
	settings.PrivateKey, settings.Host, settings.Port, settings.Command = "", host, port, clientCommand
	settings.Mode = "send"
	if mode == "send" {
		settings.Mode = "receive"
	}
	peer, err := startMovePeer(ctx, client, settings)
	if err != nil {
		return false, nil
	}
	defer peer.Close()
	if ready, err := readMovePeerReady(ctx, peer); err != nil || ready != "ready" {
		return false, nil
	}
	peerErr, serverErr := waitMovePeers(ctx, peer, server)
	if err := ctx.Err(); err != nil {
		return true, err
	}
	if peerErr == nil && serverErr == nil {
		return true, nil
	}
	for _, err := range []error{peerErr, serverErr} {
		if moveArchiveFailed(err) {
			return true, fmt.Errorf("direct project transfer: %w", err)
		}
	}
	return false, nil
}

// On a broken link the opposite archive may still be blocked in local disk
// I/O. Give it time to report a failure, then close both channels and retry.
func waitMovePeers(ctx context.Context, first, second *Process) (error, error) {
	select {
	case <-ctx.Done():
		return ctx.Err(), nil
	case <-first.done:
	case <-second.done:
		first, second = second, first
	}
	firstErr := first.Wait(ctx)
	if firstErr != nil {
		wait, cancel := context.WithTimeout(ctx, 2*time.Second)
		defer cancel()
		ctx = wait
	}
	return firstErr, second.Wait(ctx)
}

func startMovePeer(ctx context.Context, connection *Connection, settings movePeerSettings) (*Process, error) {
	process, err := StartProcess(ctx, connection, "python3 -I -u -c "+Quote(workspaceMoveDirectScript))
	if err != nil {
		return nil, err
	}
	if err := json.NewEncoder(process).Encode(settings); err != nil {
		process.Close()
		return nil, err
	}
	if err := process.CloseWrite(); err != nil {
		process.Close()
		return nil, err
	}
	return process, nil
}

func readMovePeerReady(ctx context.Context, process *Process) (string, error) {
	type result struct {
		line string
		err  error
	}
	reply := make(chan result, 1)
	go func() {
		line, err := bufio.NewReaderSize(process, 64).ReadSlice('\n')
		reply <- result{strings.TrimSpace(string(line)), err}
	}()
	timer := time.NewTimer(8 * time.Second)
	defer timer.Stop()
	select {
	case r := <-reply:
		return r.line, r.err
	case <-timer.C:
		return "", errors.New("direct project transfer endpoint did not respond")
	case <-ctx.Done():
		return "", ctx.Err()
	}
}

func moveArchiveFailed(err error) bool {
	var native *ssh.ExitError
	var daemon *DaemonExitError
	return (errors.As(err, &native) && native.ExitStatus() == directArchiveFailure) ||
		(errors.As(err, &daemon) && daemon.Code == directArchiveFailure)
}
