package agent

import (
	"context"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestQuestionAnswerPersistsWithoutUndoingUserPause(t *testing.T) {
	var turns atomic.Int32
	engine, record := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		turns.Add(1)
		return providers.Result{Text: "Unexpected inference", UsageKnown: true}, nil
	}))
	if err := engine.Stop(record.ID); err != nil {
		t.Fatal(err)
	}
	result, err := engine.question(record, "question_ask", map[string]any{"title": "Required selection", "mode": "blocking"})
	if err != nil {
		t.Fatal(err)
	}
	question := result.(domain.Question)
	engine.mu.Lock()
	engine.grants[record.ID] = map[string]grant{"stale": {}}
	engine.mu.Unlock()
	instructionRevision := engine.instructionRevision(record.ProjectID)
	for range 2 {
		if err := engine.AnswerQuestion(question.ID, "Keep waiting until I resume", "answered", ""); err != nil {
			t.Fatal(err)
		}
	}
	history, err := engine.loadHistory(record.ID)
	if err != nil || len(history) != 1 || history[0].Role != "user" || !strings.Contains(history[0].Content, question.Title) {
		t.Fatal("human question/answer pair was duplicated or misattributed", history, err)
	}
	inputs, err := engine.Store.AgentInputs(record.ID)
	if err != nil || len(inputs) != 1 || inputs[0].Status != "active" {
		t.Fatal("paused answer lost its recoverable receipt", inputs, err)
	}
	engine.mu.Lock()
	stopped, active := engine.stopRequested[record.ID], engine.running[record.ID] != nil
	remainingGrants := len(engine.grants[record.ID])
	engine.mu.Unlock()
	if !stopped || active || turns.Load() != 0 {
		t.Fatal("answer overrode an explicit user stop", stopped, active, turns.Load())
	}
	if remainingGrants != 0 || engine.instructionRevision(record.ProjectID) != instructionRevision+1 {
		t.Fatal("new answer kept stale permissions, or an idempotent retry invalidated context twice")
	}
}

func TestQuestionModesAreExplicitInPromptDiscoveryAndValidation(t *testing.T) {
	prompt, _ := freeHandSurface(domain.Agent{Role: "main"})
	if !strings.Contains(prompt, "advisory questions") || !strings.Contains(prompt, "Silence is not consent") || !strings.Contains(toolHelp, "mode?:advisory|blocking") {
		t.Fatal("missing unattended-work or authorization guidance")
	}
	if toolPolicies["question_answer"].Review != reviewRequired {
		t.Fatal("parent-answer approval changed")
	}
	engine, record := testEngine(t, nil)
	for _, mode := range []any{"", "guess", true} {
		if _, err := engine.question(record, "question_ask", map[string]any{"title": "Test", "mode": mode}); err == nil {
			t.Fatal("invalid explicit mode was silently treated as advisory", mode)
		}
	}
}
