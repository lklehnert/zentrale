package agent

import (
	"context"
	"errors"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/providers"
)

func TestFileOperationDeadlineCancelsConnectionWait(t *testing.T) {
	engine, record := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		t.Error("a stalled pre-approval read must not invoke the provider")
		return providers.Result{}, nil
	}))
	entry := engine.connectionEntry(record.ID)
	entry.mutex.Lock()
	defer entry.mutex.Unlock()
	for _, action := range []string{"read_file", workspaceInspectionAction} {
		t.Run(action, func(t *testing.T) {
			ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
			defer cancel()
			done := make(chan error, 1)
			go func() {
				_, err := engine.file(ctx, record, action, map[string]any{"path": "file.txt"})
				done <- err
			}()
			select {
			case err := <-done:
				if !errors.Is(err, context.DeadlineExceeded) || !strings.Contains(err.Error(), action+" timed out during environment connection") {
					t.Fatalf("missing bounded, phase-specific failure: %v", err)
				}
			case <-time.After(2 * time.Second):
				t.Fatal("file deadline did not interrupt the connection-state wait")
			}
		})
	}
}
