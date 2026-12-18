package agent

import (
	"context"
	"database/sql"
	"errors"
	"net"
	"net/netip"
	"regexp"
	"strconv"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
	"golang.org/x/crypto/ssh"
)

const agentSSHExec = "ssh_exec"

var agentSSHTools = []providers.Tool{{
	Name: agentSSHExec,
	Description: "Run a non-interactive command on an SSH destination authorized by the project owner. " +
		"Use only for remote work requested by the user. Uses this project agent's SSH identity via its project VM. " +
		"Returns combined output and an exit code. For an unconfigured destination, ask the user to add it under SSH access in this agent's menu.",
	Schema: objectSchema(map[string]any{
		"target":         textProperty("SSH destination, user@host or user@host:port"),
		"command":        textProperty("Command to run on the SSH destination"),
		"timeoutSeconds": integerProperty(1, 1700),
	}, "target", "command"),
}}

type AgentSSHAccess struct {
	PublicKey           string                     `json:"publicKey"`
	CompatiblePublicKey string                     `json:"compatiblePublicKey,omitempty"`
	Targets             []datastore.AgentSSHTarget `json:"targets"`
}

func (engine *Engine) AgentSSHAccess(agentID string, createCompatible bool) (AgentSSHAccess, error) {
	var access AgentSSHAccess
	var err error
	access.PublicKey, err = engine.agentSSHPublicKey(agentID, false, true)
	if err != nil {
		return access, err
	}
	access.CompatiblePublicKey, err = engine.agentSSHPublicKey(agentID, true, createCompatible)
	if err != nil && (createCompatible || !errors.Is(err, sql.ErrNoRows)) {
		return access, err
	}
	access.Targets, err = engine.Store.AgentSSHTargets(agentID)
	return access, err
}

func (engine *Engine) agentSSHPublicKey(agentID string, compatibility, create bool) (string, error) {
	signer, err := engine.agentSSHSigner(agentID, compatibility, create)
	if err != nil {
		return "", err
	}
	return strings.TrimSpace(string(ssh.MarshalAuthorizedKey(signer.PublicKey()))) + " zentrale-" + agentID, nil
}

func (engine *Engine) agentSSHSigner(agentID string, compatibility, create bool) (ssh.Signer, error) {
	key, err := engine.Store.AgentSSHKey(agentID, compatibility, create)
	if err != nil {
		return nil, err
	}
	defer clear(key)
	return ssh.ParsePrivateKey(key)
}

func (engine *Engine) SetAgentSSHTarget(agentID string, target datastore.AgentSSHTarget, remove bool) error {
	address, err := parseAgentSSHAddress(target.Address)
	if err != nil {
		return err
	}
	if remove {
		return engine.Store.RemoveAgentSSHTarget(agentID, address.String())
	}
	key, err := parseAgentSSHHostKey(target.HostKey)
	if err != nil {
		return err
	}
	if _, err := engine.Store.AgentSSHKey(agentID, target.Compatibility, true); err != nil {
		return err
	}
	target.Address = address.String()
	target.HostKey = strings.TrimSpace(string(ssh.MarshalAuthorizedKey(key)))
	return engine.Store.SaveAgentSSHTarget(agentID, target)
}

func parseAgentSSHHostKey(value string) (ssh.PublicKey, error) {
	value = strings.TrimSpace(value)
	key, _, options, rest, err := ssh.ParseAuthorizedKey([]byte(value))
	if err != nil || len(options) != 0 || len(rest) != 0 || strings.ContainsAny(value, "\r\n") {
		return nil, errors.New("enter the server's public SSH host key as one OpenSSH line")
	}
	return key, nil
}

type agentSSHAddress struct{ user, host, port string }

func (address agentSSHAddress) String() string {
	if address.port == "22" {
		return address.user + "@" + address.host
	}
	return address.user + "@" + net.JoinHostPort(address.host, address.port)
}

var sshUsername = regexp.MustCompile(`^[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,127}$`)
var sshHostname = regexp.MustCompile(`^[a-zA-Z0-9][a-zA-Z0-9.-]{0,252}$`)

func parseAgentSSHAddress(value string) (agentSSHAddress, error) {
	invalid := errors.New("enter an SSH destination as user@host or user@host:port")
	user, endpoint, ok := strings.Cut(strings.TrimSpace(value), "@")
	if !ok || !sshUsername.MatchString(user) {
		return agentSSHAddress{}, invalid
	}
	host, port := strings.ToLower(endpoint), "22"
	if parsedHost, parsedPort, err := net.SplitHostPort(host); err == nil {
		host, port = parsedHost, parsedPort
	} else if strings.HasPrefix(host, "[") && strings.HasSuffix(host, "]") {
		host = host[1 : len(host)-1]
	}
	number, err := strconv.ParseUint(port, 10, 16)
	if err != nil || number == 0 {
		return agentSSHAddress{}, invalid
	}
	if ip, err := netip.ParseAddr(host); err == nil && ip.Zone() == "" {
		host = ip.String()
	} else if !sshHostname.MatchString(host) {
		return agentSSHAddress{}, invalid
	}
	return agentSSHAddress{user: user, host: host, port: strconv.FormatUint(number, 10)}, nil
}

type sshTunnel func(context.Context, string) (*remote.Process, error)

func (engine *Engine) runAgentSSH(ctx context.Context, record domain.Agent, tunnel sshTunnel, args map[string]any) (any, error) {
	address, err := parseAgentSSHAddress(stringArg(args, "target"))
	if err != nil {
		return nil, err
	}
	var project domain.Project
	if err := engine.Store.Load("project", record.ProjectID, &project); err != nil {
		return nil, err
	}
	if project.Archived {
		return nil, errors.New("the project is archived")
	}
	target, err := engine.Store.AgentSSHTarget(record.ID, address.String())
	if errors.Is(err, sql.ErrNoRows) {
		return nil, errors.New("SSH destination is not configured in this agent's SSH access settings")
	}
	if err != nil {
		return nil, err
	}
	command := stringArg(args, "command")
	if strings.TrimSpace(command) == "" || strings.ContainsRune(command, 0) {
		return nil, errors.New("an SSH command is required")
	}
	timeout := 300.0
	if seconds, ok := args["timeoutSeconds"].(float64); ok {
		timeout = min(max(seconds, 1), 1700)
	}
	ctx, cancel := context.WithTimeout(ctx, time.Duration(timeout*float64(time.Second)))
	defer cancel()
	hostKey, err := parseAgentSSHHostKey(target.HostKey)
	if err != nil {
		return nil, err
	}
	signer, err := engine.agentSSHSigner(record.ID, target.Compatibility, false)
	if err != nil {
		return nil, err
	}
	stream, err := tunnel(ctx, remote.SSHStreamCommand(address.host, address.port))
	if err != nil {
		return nil, err
	}
	defer stream.Close()
	if current, err := engine.Store.AgentSSHTarget(record.ID, address.String()); err != nil || current != target {
		return nil, errors.New("SSH destination was changed or removed while setting up the connection")
	}
	algorithms := []string{hostKey.Type()}
	switch hostKey.Type() {
	case ssh.KeyAlgoRSA:
		algorithms = []string{ssh.KeyAlgoRSASHA512, ssh.KeyAlgoRSASHA256}
	case ssh.CertAlgoRSAv01:
		algorithms = []string{ssh.CertAlgoRSASHA512v01, ssh.CertAlgoRSASHA256v01}
	}
	return remote.RunSSHCommand(ctx, stream, net.JoinHostPort(address.host, address.port), &ssh.ClientConfig{
		User: address.user, Auth: []ssh.AuthMethod{ssh.PublicKeys(signer)},
		HostKeyCallback: ssh.FixedHostKey(hostKey), HostKeyAlgorithms: algorithms,
	}, command)
}
