package remote

import (
	"bytes"
	"context"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"slices"
	"strings"

	"golang.org/x/crypto/ssh"
)

//go:embed scripts/ssh_key_rotation.py
var editAuthorizedKeys string

func (connector *Connector) StageSSHKey(ctx context.Context, id, route string, current, replacement []byte) error {
	oldPublic, err := PublicKey(current)
	if err != nil {
		return err
	}
	if err := connector.editSSHAuthorization(ctx, id, route, "stage", oldPublic, replacement, current); err != nil {
		return err
	}
	verified, err := connector.dialRotation(ctx, id, route, replacement)
	if err != nil {
		return fmt.Errorf("verify replacement key: %w", err)
	}
	verified.Close()
	return nil
}

func (connector *Connector) RetireSSHKey(ctx context.Context, id, route, oldPublic string, replacement []byte) error {
	return connector.editSSHAuthorization(ctx, id, route, "retire", oldPublic, replacement, replacement)
}

func (connector *Connector) editSSHAuthorization(ctx context.Context, id, route, action, oldPublic string, replacement, login []byte) error {
	newPublic, err := PublicKey(replacement)
	if err != nil {
		return err
	}
	input, err := json.Marshal([]string{action, oldPublic, newPublic})
	if err != nil {
		return err
	}
	connection, err := connector.dialRotation(ctx, id, route, login)
	if err != nil {
		return err
	}
	defer connection.Close()
	if err := connector.checkRotationRoute(id, route); err != nil {
		return err
	}
	output, err := RunPipe(ctx, connection, "python3 -c "+Quote(editAuthorizedKeys), bytes.NewReader(input))
	if err != nil {
		return err
	}
	if !slices.Contains(strings.Split(output, "\n"), "zentrale: authorized_keys updated") {
		return errors.New("SSH server did not confirm the authorization update")
	}
	return nil
}

func (connector *Connector) checkRotationRoute(id, expected string) error {
	if err := connector.RequireWorkTarget(id); err != nil {
		return err
	}
	route, err := connector.SSHRoute(id)
	if err != nil {
		return err
	}
	if route != expected {
		return errors.New("SSH route changed during key rotation")
	}
	return nil
}

func (connector *Connector) dialRotation(ctx context.Context, id, route string, raw []byte) (*Connection, error) {
	if err := connector.checkRotationRoute(id, route); err != nil {
		return nil, err
	}
	signer, err := ssh.ParsePrivateKey(PrivateKeyPEM(raw))
	if err != nil {
		return nil, err
	}
	proof := &rotationSigner{Signer: signer}
	connection, err := connector.dialNativeWithIdentity(ctx, id, proof)
	if err != nil {
		return nil, err
	}
	if !proof.signed {
		connection.Close()
		return nil, errors.New("SSH server did not require the supplied key")
	}
	return connection, nil
}

type rotationSigner struct {
	ssh.Signer
	signed bool
}

func (signer *rotationSigner) Sign(rand io.Reader, data []byte) (*ssh.Signature, error) {
	signature, err := signer.Signer.Sign(rand, data)
	signer.signed = err == nil
	return signature, err
}
