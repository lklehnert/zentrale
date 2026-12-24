package agent

import (
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"net"
	"strings"

	"github.com/lklehnert/zentrale/domain"
	"golang.org/x/crypto/ssh"
)

// This state has no database handle or durable agent ID. A socket owns it
// until Close, including the host keys learned after authentication.
type privateGit struct {
	signer, compatible ssh.Signer
	hosts              map[string]ssh.PublicKey
	sources            []domain.Repository
}

func (chat *PrivateChat) SSHAccess(createCompatible bool) (AgentSSHAccess, error) {
	chat.mu.Lock()
	defer chat.mu.Unlock()
	var access AgentSSHAccess
	if chat.ctx.Err() != nil {
		return access, errGitDenied
	}
	public, err := chat.git.publicKey()
	if err != nil {
		return access, err
	}
	access.PublicKey = public
	if createCompatible && chat.git.compatible == nil {
		key, err := ecdsa.GenerateKey(elliptic.P521(), rand.Reader)
		if err != nil {
			return access, err
		}
		chat.git.compatible, err = ssh.NewSignerFromKey(key)
		if err != nil {
			return access, err
		}
	}
	if chat.git.compatible != nil {
		access.CompatiblePublicKey = strings.TrimSpace(string(ssh.MarshalAuthorizedKey(chat.git.compatible.PublicKey())))
	}
	return access, nil
}

func (git *privateGit) publicKey() (string, error) {
	if git.signer == nil {
		key, err := ssh.GenerateCompositeKey(ssh.KeyAlgoMLDSA44Ed25519)
		if err != nil {
			return "", err
		}
		git.signer, err = ssh.NewSignerFromKey(key)
		if err != nil {
			return "", err
		}
		git.hosts = make(map[string]ssh.PublicKey)
	}
	return strings.TrimSpace(string(ssh.MarshalAuthorizedKey(git.signer.PublicKey()))), nil
}

func (chat *PrivateChat) EditRepository(address string, remove, writable bool) ([]domain.Repository, error) {
	chat.mu.Lock()
	defer chat.mu.Unlock()
	if chat.ctx.Err() != nil || !chat.VMEnabled {
		return nil, errGitDenied
	}
	list, err := editRepository(chat.git.sources, address, remove, writable)
	if err == nil {
		chat.git.sources = list
	}
	return list, err
}

func (git *privateGit) access(repository string, address agentSSHAddress, _ string, push bool) (*ssh.ClientConfig, func() error, error) {
	if !allowsGit(git.sources, repository, push) {
		return nil, nil, errGitDenied
	}
	if _, err := git.publicKey(); err != nil {
		return nil, nil, err
	}
	host := address.hostKeyID()
	observed := git.hosts[host]
	signers := []ssh.Signer{git.signer}
	if git.compatible != nil {
		signers = append(signers, git.compatible)
	}
	cfg := &ssh.ClientConfig{User: address.user, Auth: []ssh.AuthMethod{ssh.PublicKeys(signers...)}}
	cfg.HostKeyCallback = func(hostname string, peer net.Addr, key ssh.PublicKey) error {
		if observed == nil {
			observed = key
		}
		return ssh.FixedHostKey(observed)(hostname, peer, key)
	}
	return cfg, func() error { git.hosts[host] = observed; return nil }, nil
}
