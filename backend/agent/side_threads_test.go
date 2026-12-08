package agent

import (
	"context"
	"errors"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestAttachedSideThreadResumesPrivateHistoryAcrossEngineRestart(t *testing.T) {
	const question = "Which file was observed?"
	const answer = "The original report."
	var calls atomic.Int32
	provider := providerFunction(func(_ context.Context, req providers.Request) (providers.Result, error) {
		switch calls.Add(1) {
		case 1:
			if !strings.Contains(JSON(req.Messages), "Original public evidence") {
				t.Error("initial side turn lacks the parent reference")
			}
			return providers.Result{Text: answer}, nil
		case 2:
			history := JSON(req.Messages)
			if !strings.Contains(history, question) || !strings.Contains(history, answer) ||
				strings.Contains(history, "New parent evidence") {
				t.Error("resumed side history changed its reference or omitted the original exchange")
			}
			return providers.Result{Text: "The restored answer uses that evidence."}, nil
		default:
			return providers.Result{}, errors.New("unexpected repeated sampling")
		}
	})
	engine, record := testEngine(t, nil)
	useCodexTestProvider(t, engine, provider)
	var project domain.Project
	if err := engine.Store.Load("project", record.ProjectID, &project); err != nil {
		t.Fatal(err)
	}
	project.MemberIDs = append(project.MemberIDs, "other-account")
	if err := engine.Store.Save("project", project.ID, "", project); err != nil {
		t.Fatal(err)
	}
	if err := engine.appendMessage(record.ID, "assistant", "Original public evidence", "", "", ""); err != nil {
		t.Fatal(err)
	}
	opened, err := engine.OpenAttachedSide(t.Context(), project.Owner(), record.ID, "new")
	if err != nil {
		t.Fatal(err)
	}
	id := opened.ThreadID()
	if id == "" {
		t.Fatal("attached side chat has no durable ID")
	}
	if _, err := engine.OpenAttachedSide(t.Context(), project.Owner(), record.ID, id); err == nil {
		t.Fatal("a second live caller can write the same side chat")
	}
	if value, err := opened.AskWithID(t.Context(), "first", question, nil); err != nil || value != answer {
		t.Fatal(value, err)
	}
	opened.Close()
	if err := engine.appendMessage(record.ID, "assistant", "New parent evidence", "", "", ""); err != nil {
		t.Fatal(err)
	}
	engine.Close()
	restarted, err := New(engine.Store, provider)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(restarted.Close)
	if _, err := restarted.OpenAttachedSide(t.Context(), "other-account", record.ID, id); err == nil {
		t.Fatal("another project member can read an account's private side chat")
	}
	list, err := restarted.ListSideThreads("other-account", record.ID, 10, 0)
	if err != nil || len(list) != 0 {
		t.Fatal("another project member can list a private side chat", list, err)
	}
	resumed, err := restarted.OpenAttachedSide(t.Context(), project.Owner(), record.ID, id)
	if err != nil {
		t.Fatal(err)
	}
	defer resumed.Close()
	if result := resumed.RecentExchanges(); len(result) != 1 || result[0].Answer != answer {
		t.Fatal("completed exchange was not restored", result)
	}
	if value, err := resumed.AskWithID(t.Context(), "first", question, nil); err != nil || value != answer || calls.Load() != 1 {
		t.Fatal("explicit replay resampled a completed side exchange", value, err, calls.Load())
	}
	if _, err := resumed.AskWithID(t.Context(), "first", "Different text", nil); err == nil {
		t.Fatal("used the same side exchange ID for a different question")
	}
	if _, err := resumed.AskWithID(t.Context(), "follow-up", "Can you clarify?", nil); err != nil {
		t.Fatal(err)
	}
	exchanges, err := restarted.SideThreadExchanges(project.Owner(), record.ID, id, 1, 1)
	if err != nil || len(exchanges) != 1 || exchanges[0].ID != "follow-up" {
		t.Fatal("side exchange pagination", exchanges, err)
	}
	main, err := restarted.Store.MessageHistory(t.Context(), record.ID)
	if err != nil || len(main) != 2 || restarted.AgentWorkerActive(record.ID) {
		t.Fatal("attached side conversation mutated main history or scheduling", main, err)
	}
	if err := restarted.DeleteSideThread("other-account", record.ID, id); err == nil {
		t.Fatal("another project member deleted the private side thread")
	}
	resumed.Close()
	if err := restarted.DeleteSideThread(project.Owner(), record.ID, id); err != nil {
		t.Fatal(err)
	}
}
