package agent

import (
	"context"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestShutdownDoesNotReopenSuccessfullyFinishedTurn(t *testing.T) {
	engine, record := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		return providers.Result{}, nil
	}))
	if err := engine.beginAgentRun(record.ID); err != nil {
		t.Fatal(err)
	}
	if err := engine.Store.Patch("agent", record.ID, map[string]any{"error": "service shut down"}); err != nil {
		t.Fatal(err)
	}
	engine.cancel()
	engine.finishAgent(record.ID, nil)
	var stored domain.Agent
	if err := engine.Store.Load("agent", record.ID, &stored); err != nil {
		t.Fatal(err)
	}
	if stored.Status != "idle" || stored.Error != "" {
		t.Fatalf("completed turn marked for restart: %+v", stored)
	}
}
