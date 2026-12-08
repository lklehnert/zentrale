package harnesseval

import (
	"context"
	"errors"
	"io"
	"os/exec"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/testssh"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

func evaluationStore(t *testing.T) *datastore.Instance {
	t.Helper()
	store, err := datastore.Open("")
	if err != nil {
		t.Fatal(err)
	}

	t.Cleanup(func() { _ = store.Close() })
	peer, err := testssh.StartWithCommandHandler(func(command string, stdin io.Reader, stdout, stderr io.Writer) int {
		ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
		defer cancel()

		process := exec.CommandContext(ctx, "/bin/sh", "-c", command)
		process.Stdout, process.Stderr = stdout, stderr
		input, err := process.StdinPipe()
		if err != nil {
			return 1
		}

		go func() {
			_, _ = io.Copy(input, stdin)
			_ = input.Close()
		}()

		if err := process.Run(); err != nil {
			return 1
		}

		return 0
	})
	if err != nil {
		t.Fatal(err)
	}

	t.Cleanup(peer.Close)
	key, err := store.GenerateSSHKey()
	if err != nil {
		t.Fatal(err)
	}

	public, err := remote.DecodePublicKey(peer.PublicKey)
	if err != nil {
		t.Fatal(err)
	}

	if err := store.TrustSSHKey(public); err != nil {
		t.Fatal(err)
	}

	machine := domain.Machine{
		ID:      "eval-machine",
		Name:    "Evaluation peer",
		Host:    peer.Host,
		Port:    peer.Port,
		User:    "developer",
		KeyID:   key.ID,
		Sandbox: "none",
	}

	_ = store.Save("machine", machine.ID, "", machine)

	for _, kind := range []string{
		"openai",
		"anthropic",
		"gemini",
		"mistral",
		"openrouter",
		"litellm",
		"opencode",
	} {
		_ = store.Save("provider", kind, "", domain.Provider{
			ID:      kind,
			Kind:    kind,
			BaseURL: "https://fixture.invalid",
		})

		_ = store.Save(
			"model",
			kind+":fixture",
			kind,
			domain.LanguageModel{
				ID:            "fixture",
				ProviderID:    kind,
				ContextWindow: 128000,
				PricesKnown:   true,
				InputPrice:    1,
				OutputPrice:   2,
			},
		)
	}

	_ = store.Save("provider", "approver", "", domain.Provider{ID: "approver", Kind: "openai"})
	_ = store.Save(
		"model",
		"approver:fixture",
		"approver",
		domain.LanguageModel{
			ID:            "fixture",
			ProviderID:    "approver",
			ContextWindow: 128000,
			PricesKnown:   true,
		},
	)

	return store
}

// Scripted decisions test the real harness/SSH/verifier path, not model quality.
type unexpectedInference struct{ t *testing.T }

func (fixture unexpectedInference) Complete(context.Context, providers.Request) (providers.Result, error) {
	fixture.t.Error("inference ran without a project MicroVM")
	return providers.Result{}, errors.New("unexpected inference")
}

func TestEvaluationReportsUnavailableMicroVMAndHonorsCaseSelection(t *testing.T) {
	store := evaluationStore(t)
	plan := Plan{
		MachineID: "eval-machine",
		Models: []domain.ModelChoice{
			{
				ProviderID: "openai",
				ModelID:    "fixture",
			},
		},
		Approver: domain.ModelChoice{
			ProviderID: "approver",
			ModelID:    "fixture",
		},
		Cases: []string{
			"focused-edit",
		},
		RunTimeoutSeconds: 10,
	}

	report, err := Run(t.Context(), store, unexpectedInference{t}, plan)
	if err != nil ||
		len(report.Runs) != 1 ||
		report.Runs[0].Passed ||
		!strings.Contains(report.Runs[0].Error, "requires the built-in project MicroVM") {
		t.Fatal(report, err)
	}

	if strings.Contains(agent.JSON(report), "x509_data") ||
		strings.Contains(agent.JSON(report), "credential") {
		t.Fatal("report contains connection secrets")
	}
}
