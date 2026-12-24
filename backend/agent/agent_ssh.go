package agent

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"net"
	"net/netip"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
	"golang.org/x/crypto/ssh"
	"golang.org/x/crypto/ssh/knownhosts"
)

const agentSSHKnownHosts = "ssh_known_hosts"

var agentSSHTools = []providers.Tool{{
	Name: "ssh_exec",
	Description: "Run a non-interactive command on an SSH destination the user asks you to use. " +
		"Connects via the project VM with this agent's own SSH identity and returns combined output and an exit code. " +
		"The destination account must authorize the agent's public key, shown under SSH access in its menu. " +
		"For Git packet transfers with this identity, use ssh_git.",
	Schema: objectSchema(map[string]any{
		"target":         textProperty("SSH destination, user@host or user@host:port"),
		"command":        textProperty("Command to run on the SSH destination"),
		"timeoutSeconds": integerProperty(1, 1700),
	}, "target", "command"),
}, agentGitTool, {
	Name: agentSSHKnownHosts,
	Description: "Read, replace, or remove one entry in this agent's own SSH known_hosts. " +
		"Use read to inspect the stored key after a mismatch. After a trusted rebuild, use set with the verified host key or remove the stale entry to learn the host key on the next successful sign-in.",
	Schema: objectSchema(map[string]any{
		"host": textProperty("Host or host:port from the SSH destination, without the username"),
		"operation": map[string]any{
			"type": "string", "enum": []string{"read", "set", "remove"},
		},
		"hostKey": textProperty("For set, the verified public host key as key type and base64 data"),
	}, "host", "operation"),
}}

type AgentSSHAccess struct {
	PublicKey           string `json:"publicKey"`
	CompatiblePublicKey string `json:"compatiblePublicKey,omitempty"`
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
	return access, nil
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

type agentSSHAddress struct{ user, host, port string }

func (address agentSSHAddress) hostKeyID() string {
	if address.port == "22" {
		return address.host
	}
	return net.JoinHostPort(address.host, address.port)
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

type sshTunnel func(ctx context.Context, command string, network bool) (*remote.Process, error)

func (engine *Engine) runAgentSSH(ctx context.Context, record domain.Agent, tunnel sshTunnel, args map[string]any) (any, error) {
	address, err := parseAgentSSHAddress(stringArg(args, "target"))
	if err != nil {
		return nil, err
	}
	command := stringArg(args, "command")
	if strings.TrimSpace(command) == "" || strings.ContainsRune(command, 0) {
		return nil, errors.New("an SSH command is required")
	}
	ctx, cancel := agentSSHTimeout(ctx, args)
	defer cancel()
	config, confirmHost, err := engine.prepareAgentSSH(record, address)
	if err != nil {
		return nil, err
	}
	stream, err := tunnel(ctx, remote.SSHStreamCommand(address.host, address.port), true)
	if err != nil {
		return nil, err
	}
	return remote.RunSSHCommand(ctx, stream, net.JoinHostPort(address.host, address.port), config, confirmHost, command)
}

func agentSSHTimeout(ctx context.Context, args map[string]any) (context.Context, context.CancelFunc) {
	timeout := 300.0
	if seconds, ok := args["timeoutSeconds"].(float64); ok {
		timeout = min(max(seconds, 1), 1700)
	}
	return context.WithTimeout(ctx, time.Duration(timeout*float64(time.Second)))
}

func (engine *Engine) prepareAgentSSH(record domain.Agent, address agentSSHAddress) (*ssh.ClientConfig, func() error, error) {
	if record.ChatOwnerID != "" {
		if err := engine.verifyShortChatVMOwner(record); err != nil {
			return nil, nil, err
		}
	} else {
		var project domain.Project
		if err := engine.Store.Load("project", record.ProjectID, &project); err != nil {
			return nil, nil, err
		}
		if project.Archived {
			return nil, nil, errors.New("the project is archived")
		}
	}
	signer, err := engine.agentSSHSigner(record.ID, false, true)
	if err != nil {
		return nil, nil, err
	}
	signers := []ssh.Signer{signer}
	if compatible, err := engine.agentSSHSigner(record.ID, true, false); err == nil {
		signers = append(signers, compatible)
	} else if !errors.Is(err, sql.ErrNoRows) {
		return nil, nil, err
	}
	config := &ssh.ClientConfig{User: address.user, Auth: []ssh.AuthMethod{ssh.PublicKeys(signers...)}}
	confirmHost, err := engine.agentSSHHostTrust(record.ID, address.hostKeyID(), config)
	return config, confirmHost, err
}

func (engine *Engine) agentSSHHostTrust(agentID, host string, config *ssh.ClientConfig) (func() error, error) {
	stored, err := engine.Store.AgentSSHHostKey(agentID, host)
	if errors.Is(err, sql.ErrNoRows) {
		var observed ssh.PublicKey
		config.HostKeyCallback = func(hostname string, peer net.Addr, key ssh.PublicKey) error {
			if observed == nil {
				observed = key
			}
			return ssh.FixedHostKey(observed)(hostname, peer, key)
		}
		return func() error {
			key := strings.TrimSpace(string(ssh.MarshalAuthorizedKey(observed)))
			saved, err := engine.Store.RememberAgentSSHHostKey(agentID, host, key)
			if err == nil && saved != key {
				err = errors.New("SSH host key changed during connection setup")
			}
			return err
		}, nil
	}
	if err != nil {
		return nil, err
	}
	hostKey, _, _, _, err := ssh.ParseAuthorizedKey([]byte(stored))
	if err != nil {
		return nil, err
	}
	config.HostKeyCallback = func(hostname string, peer net.Addr, offered ssh.PublicKey) error {
		if err := ssh.FixedHostKey(hostKey)(hostname, peer, offered); err != nil {
			return fmt.Errorf("SSH host key changed for %s. Expected %s, received %s. Offered key: %s. This agent's entry can be edited with ssh_known_hosts",
				host, ssh.FingerprintSHA256(hostKey), ssh.FingerprintSHA256(offered),
				strings.TrimSpace(string(ssh.MarshalAuthorizedKey(offered))))
		}
		return nil
	}
	config.HostKeyAlgorithms = []string{hostKey.Type()}
	switch hostKey.Type() {
	case ssh.KeyAlgoRSA:
		config.HostKeyAlgorithms = []string{ssh.KeyAlgoRSASHA512, ssh.KeyAlgoRSASHA256}
	case ssh.CertAlgoRSAv01:
		config.HostKeyAlgorithms = []string{ssh.CertAlgoRSASHA512v01, ssh.CertAlgoRSASHA256v01}
	}
	// Prefer the stored key type. If the machine now offers a different type,
	// still run the host-key check to report its fingerprint.
	for _, algorithm := range ssh.SupportedAlgorithms().HostKeys {
		if !slices.Contains(config.HostKeyAlgorithms, algorithm) {
			config.HostKeyAlgorithms = append(config.HostKeyAlgorithms, algorithm)
		}
	}
	return nil, nil
}

func (engine *Engine) editAgentSSHKnownHosts(agentID string, args map[string]any) (string, error) {
	address, err := parseAgentSSHAddress("ssh@" + strings.TrimSpace(stringArg(args, "host")))
	if err != nil {
		return "", errors.New("enter an SSH host or host:port")
	}
	host := address.hostKeyID()
	var key string
	switch stringArg(args, "operation") {
	case "read":
		key, err = engine.Store.AgentSSHHostKey(agentID, host)
		if errors.Is(err, sql.ErrNoRows) {
			return "No known_hosts entry for " + host, nil
		}
	case "set":
		value := strings.TrimSpace(stringArg(args, "hostKey"))
		parsed, _, options, rest, parseErr := ssh.ParseAuthorizedKey([]byte(value))
		if parseErr != nil || len(options) != 0 || len(rest) != 0 || strings.ContainsAny(value, "\r\n") {
			return "", errors.New("enter one public SSH host key as key type and base64 data")
		}
		key = strings.TrimSpace(string(ssh.MarshalAuthorizedKey(parsed)))
		err = engine.Store.SetAgentSSHHostKey(agentID, host, key)
	case "remove":
		return "Removed known_hosts entry for " + host, engine.Store.SetAgentSSHHostKey(agentID, host, "")
	default:
		return "", errors.New("choose read, set, or remove")
	}
	if err != nil {
		return "", err
	}
	return knownhosts.Normalize(net.JoinHostPort(address.host, address.port)) + " " + key, nil
}
