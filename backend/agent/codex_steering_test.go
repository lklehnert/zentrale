package agent

import (
	"context"
	"errors"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/codextest"
	"github.com/lklehnert/zentrale/providers"
)

func TestCodexSteersAnActiveTurnAndLeavesQueuedInputForLater(t *testing.T) {
	codextest.Require(t)
	t.Run("user turn", func(t *testing.T) { testCodexSteering(t, false, false) })
	t.Run("automatic goal turn", func(t *testing.T) { testCodexSteering(t, true, false) })
}

func TestCodexSteeredFailureStaysVisible(t *testing.T) {
	codextest.Require(t)
	testCodexSteering(t, false, true)
}

func testCodexSteering(t *testing.T, nativeGoal, fail bool) {
	t.Helper()
	engine, _ := testEngine(t, nil)
	chat := createTestShortChat(t, engine, addTestChatUser(t, engine, "codex-steering"))
	const (
		firstPrompt = "Start the fixture."
		steerPrompt = "Change the active fixture."
		queuePrompt = "Do the separate queued fixture."
		steerAnswer = "The steering reached this model request."
		queueAnswer = "The queued request is done."
	)
	first, release := make(chan struct{}, 1), make(chan struct{})
	var samples atomic.Int32
	var releaseOnce sync.Once
	releaseSample := func() { releaseOnce.Do(func() { close(release) }) }
	useCodexTestProvider(t, engine, providerFunction(func(ctx context.Context, request providers.Request) (providers.Result, error) {
		var user string
		for _, message := range request.Messages {
			if message.Role == "user" {
				user += message.Content
			}
		}
		if strings.Contains(user, queuePrompt) {
			if !strings.Contains(JSON(request.Messages), steerAnswer) {
				t.Error("queued input leaked into the steered turn")
			}
			return providers.Result{Text: queueAnswer}, nil
		}
		if count := strings.Count(user, steerPrompt); count != 0 {
			if fail {
				return providers.Result{}, errors.New("fixture failure after steering")
			}
			if count != 1 {
				t.Error("steering reached the model multiple times")
			}
			if nativeGoal && !slices.ContainsFunc(request.Messages, func(message domain.Message) bool {
				return message.CallID == "finish-fixture-goal"
			}) {
				return responseCalls(providers.Call{
					ID: "finish-fixture-goal", Name: "update_goal", Arguments: map[string]any{"status": "complete"},
				}), nil
			}
			return providers.Result{Text: steerAnswer}, nil
		}
		if nativeGoal {
			switch samples.Add(1) {
			case 1:
				return responseCalls(providers.Call{
					ID: "start-fixture-goal", Name: "create_goal", Arguments: map[string]any{"objective": "Finish the fixture."},
				}), nil
			case 2:
				return providers.Result{Text: "The fixture goal is started."}, nil
			}
		}
		select {
		case first <- struct{}{}:
		default:
		}
		select {
		case <-ctx.Done():
			return providers.Result{}, ctx.Err()
		case <-release:
			return providers.Result{Text: "The original sample ended."}, nil
		}
	}))
	defer releaseSample()
	events, unsubscribe := engine.Subscribe()
	defer unsubscribe()
	ctx, cancel := context.WithTimeout(t.Context(), 15*time.Second)
	defer cancel()
	if err := engine.Prompt(chat.ID, firstPrompt); err != nil {
		t.Fatal(err)
	}
	select {
	case <-first:
	case <-ctx.Done():
		t.Fatal("the initial turn did not reach the model")
	}
	if !fail {
		if _, err := engine.SubmitInput(chat.ID, "queued-input", queuePrompt, "queue"); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := engine.SubmitInput(chat.ID, "steering-input", steerPrompt, "steer"); err != nil {
		t.Fatal(err)
	}
	delivered := false
	for !delivered {
		select {
		case event, open := <-events:
			if !open {
				t.Fatal("event subscription closed before steering arrived")
			}
			var message domain.Message
			if event.AgentID == chat.ID && event.Type == "message" &&
				decode(event.Data, &message) == nil && message.ID == "steering-input" {
				if !fail {
					var queued domain.AgentInput
					if err := engine.Store.Load("agent_input", "queued-input", &queued); err != nil || queued.Status != "queued" {
						t.Fatalf("queued input was delivered with steering: %+v, %v", queued, err)
					}
				}
				delivered = true
			}
		case <-ctx.Done():
			t.Fatal("Codex did not accept the steering while the current model request was still running")
		}
	}
	releaseSample()
	if fail {
		waitForAgent(t, engine, chat.ID)
		// finishAgent and the restart decision share this lock. A transient
		// error event before an empty restart must not satisfy the test.
		engine.configMu.Lock()
		defer engine.configMu.Unlock()
		state := engine.RunState(chat.ID)
		if state.Phase != "error" || state.Error == "" || engine.AgentWorkerActive(chat.ID) {
			t.Fatalf("lost the steered turn failure: %+v", state)
		}
		return
	}
	if final := waitForAgent(t, engine, chat.ID); final.Status != "idle" {
		t.Fatal(final.Error)
	}
	history, err := engine.Store.MessageHistory(t.Context(), chat.ID)
	if err != nil {
		t.Fatal(err)
	}
	var messages []string
	for _, entry := range history {
		if entry.Role == "user" || entry.Role == "assistant" {
			messages = append(messages, entry.Content)
		}
	}
	text := strings.Join(messages, "\n")
	if strings.Count(text, steerPrompt) != 1 || !strings.Contains(text, steerAnswer+"\n"+queuePrompt+"\n"+queueAnswer) {
		t.Fatalf("steering or queue delivery is missing from history: %v", messages)
	}
}
