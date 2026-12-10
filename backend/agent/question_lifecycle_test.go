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
	question := domain.Question{ID: "old-question", AgentID: record.ID, Title: "Required selection", Mode: domain.QuestionBlocking, Status: "open"}
	if err := engine.Store.Save("question", question.ID, record.ID, question); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if err := engine.AnswerQuestion(question.ID, "Keep waiting until I resume", "answered", ""); err != nil {
			t.Fatal(err)
		}
	}
	history, err := engine.Store.MessageHistory(t.Context(), record.ID)
	if err != nil || len(history) != 1 || history[0].Role != "user" || !strings.Contains(history[0].Content, question.Title) {
		t.Fatal("human question/answer pair was duplicated or misattributed", history, err)
	}
	inputs, err := engine.Store.AgentInputs(record.ID)
	if err != nil || len(inputs) != 1 || inputs[0].Status != "active" {
		t.Fatal("paused answer lost its recoverable receipt", inputs, err)
	}
	engine.mu.Lock()
	stopped, active := engine.stopRequested[record.ID], engine.running[record.ID] != nil
	engine.mu.Unlock()
	if !stopped || active || turns.Load() != 0 {
		t.Fatal("answer overrode an explicit user stop", stopped, active, turns.Load())
	}

}
