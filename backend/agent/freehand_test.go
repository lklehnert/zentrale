package agent

import (
	"context"
	"slices"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestFreeHandProjectModelSurface(t *testing.T) {
	for _, tc := range []struct {
		name   string
		record domain.Agent
		want   []string
	}{
		{"main", domain.Agent{Role: "main", ProjectID: "existing"}, []string{"exec_command", "harness"}},
		{"worker", domain.Agent{Role: "subagent", AgentType: "worker"}, []string{"exec_command", "harness"}},
		{"explorer", domain.Agent{Role: "subagent", AgentType: "explorer"}, []string{"harness", "inspect_workspace", "read_file"}},
		{"reviewer", domain.Agent{Role: "subagent", AgentType: "reviewer"}, []string{"harness", "inspect_workspace", "read_file"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			prompt, tools := freeHandSurface(tc.record)
			if names := freeHandTestToolNames(tools); !slices.Equal(names, tc.want) {
				t.Fatalf("got tools %v, want %v", names, tc.want)
			}

			if readOnlySubagent(tc.record) {
				if !strings.Contains(prompt, "read-only project subagent") {
					t.Fatal("missing read-only guidance")
				}
				return
			}

			for _, action := range []string{"tool_search", "note_save", "context_compact", "usage_summary"} {
				if !strings.Contains(prompt, action) {
					t.Errorf("missing FreeHand guidance for %s", action)
				}
			}
		})
	}
}

func TestFreeHandToolSurfaceUsesDispatchGuards(t *testing.T) {
	engine := &Engine{}
	record := domain.Agent{Role: "main"}
	for _, call := range []providers.Call{
		{Name: "harness", Arguments: map[string]any{"action": "exec", "arguments": `{"command":"pwd","timeout_ms":1000,"outsideSandbox":true}`}},
		{Name: "exec_command", Arguments: map[string]any{"cmd": "pwd", "timeout_ms": 1000, "outsideSandbox": true, "justification": "try a host command"}},
	} {
		t.Run(call.Name, func(t *testing.T) {
			_, err := engine.dispatch(context.Background(), record, call)
			if err == nil || !strings.Contains(err.Error(), "outsideSandbox is unavailable") {
				t.Fatalf("expected the dispatch guard, got %v", err)
			}
		})
	}
}

func TestFreeHandUsageSummaryIsScopedToCallingAgent(t *testing.T) {
	engine, record := testEngine(t, nil)
	for _, usage := range []domain.Usage{
		{ID: "own", AgentID: record.ID, InputTokens: 120, OutputTokens: 30, Estimated: true},
		{ID: "other", AgentID: "other", InputTokens: 500, OutputTokens: 50},
	} {
		if err := engine.Store.SaveUsage(usage, domain.Agent{ID: usage.AgentID}); err != nil {
			t.Fatal(err)
		}
	}

	call := providers.Call{
		Name:      "harness",
		Arguments: map[string]any{"action": "usage_summary", "arguments": `{}`},
	}
	result, err := engine.dispatch(context.Background(), record, call)
	if err != nil {
		t.Fatal(err)
	}

	summary, ok := result.(domain.UsageSummary)
	if !ok || summary.RequestCount != 1 || summary.InputTokens != 120 || summary.OutputTokens != 30 ||
		!summary.Estimated || summary.UnknownTokenCounts != 1 || summary.UnknownPrices != 1 {
		t.Fatalf("unexpected usage summary: %+v", result)
	}

	call.Arguments["arguments"] = `{"agentId":"other"}`
	if _, err := engine.dispatch(context.Background(), record, call); err == nil {
		t.Fatal("usage_summary must not accept another agent's ID")
	}
}

func freeHandTestToolNames(tools []providers.Tool) []string {
	names := make([]string, 0, len(tools))
	for _, tool := range tools {
		names = append(names, tool.Name)
	}
	return names
}
