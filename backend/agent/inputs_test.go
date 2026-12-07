package agent

import (
	"context"
	"io"
	"os"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestInputReceiptPrecedesPreparationAndSurvivesRequestCancellation(t *testing.T) {
	entered, release := make(chan struct{}), make(chan struct{})
	var once sync.Once
	defer once.Do(func() { close(release) })

	var blocked atomic.Bool
	var calls atomic.Int32
	base := shellPeerHandler("/bin/sh", os.Environ())
	engine, record, _ := executionTestEngine(t, providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		calls.Add(1)

		if !strings.Contains(JSON(request.Messages), "STEERING_DURING_PREPARATION") {
			t.Error("inference started without steering received during setup")
		}

		return providers.Result{Text: "Done", UsageKnown: true}, nil
	}), func(command string, input io.Reader, stdout, stderr io.Writer) int {
		if strings.Contains(command, "for required in") && blocked.CompareAndSwap(false, true) {
			close(entered)
			<-release
		}

		return base(command, input, stdout, stderr)
	})

	ctx, cancel := context.WithCancel(context.Background())
	accepted := make(chan error, 1)
	go func() {
		accepted <- engine.PromptContext(ctx, record.ID, "Work after my browser closes")
	}()

	select {
	case err := <-accepted:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("receipt waited for remote preparation")
	}

	cancel()
	<-entered
	inputs, err := engine.Store.AgentInputs(record.ID)
	if err != nil || len(inputs) != 1 || calls.Load() != 0 {
		t.Fatal(inputs, calls.Load(), err)
	}

	if state := engine.RunState(record.ID); state.Phase != "connecting" {
		t.Fatal(state)
	}

	if _, err := engine.SubmitInput(record.ID, "during-preparation", "STEERING_DURING_PREPARATION", "steer"); err != nil {
		t.Fatal(err)
	}

	once.Do(func() { close(release) })

	if final := waitForAgent(t, engine, record.ID); !strings.Contains(final.Error, "requires the built-in project MicroVM") || calls.Load() != 0 {
		t.Fatal(final, calls.Load())
	}
	var queued domain.AgentInput
	if err := engine.Store.Load("agent_input", "during-preparation", &queued); err != nil || queued.Text != "STEERING_DURING_PREPARATION" {
		t.Fatalf("the later instruction was lost: %+v %v", queued, err)
	}
}

func TestSteeringLetsQuotaBoundSamplingSettle(t *testing.T) {
	engine, record := testEngine(t, nil)
	engine.mu.Lock()
	engine.running[record.ID] = func() {}
	engine.mu.Unlock()
	defer engine.removeWorker(record.ID)

	sampling, finish, ok := engine.beginSampling(t.Context(), record.ID, 0)
	if !ok {
		t.Fatal("model request was not admitted")
	}
	defer finish()
	if err := engine.admitSamplingRequest(sampling, true); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.SubmitInput(record.ID, "quota-steering", "Refine the question.", "steer"); err != nil {
		t.Fatal(err)
	}
	if sampling.Err() != nil {
		t.Fatal("steering canceled a request that needs to settle its usage", sampling.Err())
	}
	if len(engine.activeSampling) != 1 {
		t.Fatal("steering discarded settlement tracking")
	}
}
