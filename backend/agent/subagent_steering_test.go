package agent

import (
	"slices"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func steeringTestChild(t *testing.T, engine *Engine, parent domain.Agent) domain.Agent {
	t.Helper()
	child, err := engine.Create(parent.ProjectID, "Child", parent.ProviderID, "approver-provider", parent.ID)
	if err != nil {
		t.Fatal(err)
	}
	return child
}

func TestSteerAgentDiscoveryAndDecoding(t *testing.T) {
	if policy, ok := toolPolicies["steer_agent"]; !ok || policy.Review != reviewRequired {
		t.Fatal("steering must require independent approval")
	}
	if !slices.Contains(codeModeTools(), "steer_agent") {
		t.Fatal("steering unavailable in code mode")
	}
	for _, query := range []string{"steer", "subagent"} {
		if !strings.Contains(strings.Join(searchToolCatalog(query), "\n"), "steer_agent {agentId,id,text}") {
			t.Fatal("steering is not discoverable", query)
		}
	}
	arguments := map[string]any{"agentId": "child", "id": "retry-1", "text": "Continue"}
	for _, call := range []providers.Call{
		{Name: "steer_agent", Arguments: arguments},
		{Name: "harness", Arguments: map[string]any{"action": "steer_agent", "arguments": JSON(arguments)}},
		codeModeCall("steer_agent", arguments),
	} {
		request, err := decodeInteraction(call)
		if err != nil || request.Action != "steer_agent" || stringArg(request.Arguments, "text") != "Continue" {
			t.Fatal(request, err)
		}
	}
}
