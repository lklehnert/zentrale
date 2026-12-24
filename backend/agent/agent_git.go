package agent

import (
	"context"
	"errors"
	"net"
	"net/url"
	"path"
	"strings"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/gitforge"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
	"golang.org/x/crypto/ssh"
)

const agentGitToolName = "ssh_git"

var agentGitTool = providers.Tool{
	Name: agentGitToolName,
	Description: "Run native Git ls-remote, fetch, or push in the project workspace using the same agent SSH key and known_hosts as ssh_exec. " +
		"Use this for an SSH repository the user asks you to access with the agent key from SSH access. The remote must authorize that key for the operation. " +
		"For push, specify the intended refspec, e.g. HEAD:refs/heads/topic. A converted or bare checkout can be selected with directory.",
	Schema: objectSchema(map[string]any{
		"repository": textProperty("Explicit SSH Git URL including its SSH username, e.g. git@host:owner/repository.git"),
		"directory":  textProperty("Local checkout or bare Git directory within the current workspace. Defaults to its root."),
		"operation":  map[string]any{"type": "string", "enum": []string{"ls-remote", "fetch", "push"}},
		"refs": map[string]any{
			"type": "array", "items": map[string]any{"type": "string"}, "maxItems": 32,
			"description": "Ref patterns for ls-remote or refspecs for fetch or push.",
		},
		"dryRun":         map[string]any{"type": "boolean", "description": "Check a push without updating the remote."},
		"timeoutSeconds": integerProperty(1, 1700),
	}, "repository", "operation"),
}

func conversationGitTool() providers.Tool {
	tool := agentGitTool
	tool.Description = "Git via this chat's SSH key. Use only configured SSH URLs. For a new checkout run git init in run_code, fetch HEAD, then check out FETCH_HEAD."
	return tool
}

func agentGitURLParts(repository string) (string, string, error) {
	if err := domain.ValidateRepositorySSHURL(repository); err != nil {
		return "", "", err
	}
	target, repositoryPath, _ := strings.Cut(repository, ":")
	if strings.HasPrefix(repository, "ssh://") {
		parsed, err := url.Parse(repository)
		if err != nil {
			return "", "", err
		}
		target, repositoryPath = parsed.Host, parsed.Path
		if parsed.User != nil {
			target = parsed.User.Username() + "@" + target
		}
		if strings.HasPrefix(repositoryPath, "/~") {
			repositoryPath = repositoryPath[1:]
		}
	}
	if strings.HasPrefix(repositoryPath, "-") {
		return "", "", errors.New("invalid SSH repository path")
	}
	return target, repositoryPath, nil
}

func (engine *Engine) runAgentGit(ctx context.Context, record domain.Agent, tunnel sshTunnel, args map[string]any) (string, error) {
	return runGit(ctx, tunnel, args, func(repository string, address agentSSHAddress, path string, push bool) (*ssh.ClientConfig, func() error, error) {
		if record.ChatOwnerID != "" {
			var current domain.Agent
			if engine.Store.Load("agent", record.ID, &current) != nil || current.ChatOwnerID != record.ChatOwnerID || current.ExecutionTarget != record.ExecutionTarget ||
				!allowsGit(current.Repositories, repository, push) {
				return nil, nil, errGitDenied
			}
		} else if push {
			if err := engine.agentGitWritable(record.ProjectID, address, path); err != nil {
				return nil, nil, err
			}
		}
		return engine.prepareAgentSSH(record, address)
	})
}

var errGitDenied = errors.New("this repository or operation is not enabled for this conversation")

type gitAccess func(string, agentSSHAddress, string, bool) (*ssh.ClientConfig, func() error, error)

func runGit(ctx context.Context, tunnel sshTunnel, args map[string]any, access gitAccess) (string, error) {
	var request struct {
		Repository string
		Directory  string
		Operation  string
		Refs       []string
		DryRun     bool
	}
	if err := decode(JSON(args), &request); err != nil {
		return "", err
	}
	target, repositoryPath, err := agentGitURLParts(request.Repository)
	if err != nil {
		return "", err
	}
	address, err := parseAgentSSHAddress(target)
	if err != nil {
		return "", err
	}
	if len(request.Directory) > 4096 || strings.ContainsRune(request.Directory, 0) || len(request.Refs) > 32 {
		return "", errors.New("invalid Git directory or ref list")
	}
	for _, ref := range request.Refs {
		if ref == "" || len(ref) > 1024 || strings.ContainsRune(ref, 0) {
			return "", errors.New("invalid Git ref or refspec")
		}
	}
	service := "git-upload-pack"
	command := []string{request.Operation}
	switch request.Operation {
	case "ls-remote":
	case "fetch":
		command = append(command, "--no-recurse-submodules")
	case "push":
		if len(request.Refs) == 0 {
			return "", errors.New("specify the refs to push")
		}
		service = "git-receive-pack"
		command = append(command, "--recurse-submodules=no")
		if request.DryRun {
			command = append(command, "--dry-run")
		}
	default:
		return "", errors.New("choose ls-remote, fetch, or push")
	}
	if request.DryRun && request.Operation != "push" {
		return "", errors.New("dryRun is for push")
	}
	command = append(command, "--", request.Repository)
	command = append(command, request.Refs...)
	ctx, cancel := agentSSHTimeout(ctx, args)
	defer cancel()
	config, confirmHost, err := access(request.Repository, address, repositoryPath, request.Operation == "push")
	if err != nil {
		return "", err
	}
	endpoint := net.JoinHostPort(address.host, address.port)
	stream, err := tunnel(ctx, remote.SSHStreamCommand(address.host, address.port), true)
	if err != nil {
		return "", err
	}
	defer stream.Close()
	local := remote.AgentGitCommand(request.Directory, address.user+"@"+address.host, address.port, service, repositoryPath, command)
	git, err := tunnel(ctx, local, false)
	if err != nil {
		return "", err
	}
	return remote.RunAgentGit(ctx, git, stream, endpoint, config, confirmHost, service+" "+remote.Quote(repositoryPath))
}

func allowsGit(sources []domain.Repository, url string, push bool) bool {
	for _, source := range sources {
		if source.URL == url && (!push || !source.ReadOnly) {
			return true
		}
	}
	return false
}

func (engine *Engine) agentGitWritable(projectID string, address agentSSHAddress, repository string) error {
	rows, err := engine.listAll("source", &projectID)
	if err != nil {
		return err
	}
	var sources []domain.Source
	if err := decode(JSON(rows), &sources); err != nil {
		return err
	}
	endpoint := net.JoinHostPort(address.host, address.port)
	isGitHub := gitforge.UsesPublishedSSHHostKeys(endpoint)
	for _, source := range sources {
		if !source.ReadOnly {
			continue
		}
		configuredTarget, configuredPath, err := agentGitURLParts(source.URL)
		if err != nil {
			continue
		}
		configuredHost := configuredTarget[strings.IndexByte(configuredTarget, '@')+1:]
		configured, err := parseAgentSSHAddress("ssh@" + configuredHost)
		if err != nil {
			continue
		}
		configuredEndpoint := net.JoinHostPort(configured.host, configured.port)
		if configuredEndpoint != endpoint && !(isGitHub && gitforge.UsesPublishedSSHHostKeys(configuredEndpoint)) {
			continue
		}
		if sameAgentGitRepository(configuredPath, repository, isGitHub) {
			return errors.New("this repository is configured as a read-only project source")
		}
	}
	return nil
}

func sameAgentGitRepository(first, second string, isGitHub bool) bool {
	first, second = path.Clean(first), path.Clean(second)
	if isGitHub {
		first = strings.TrimSuffix(strings.ToLower(strings.Trim(first, "/")), ".git")
		second = strings.TrimSuffix(strings.ToLower(strings.Trim(second, "/")), ".git")
	}
	return first == second
}
