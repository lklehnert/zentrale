package datastore

import (
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

func TestCodexCutoverKeepsHistoryAndClosesDeliveredLegacyWork(t *testing.T) {
	store, err := Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	root := domain.Agent{ID: "main", Role: "main", Status: "interrupted"}
	child := domain.Agent{ID: "child", Role: "subagent", ParentID: root.ID, Status: "interrupted"}
	inputs := []domain.AgentInput{
		{ID: "already-started", AgentID: root.ID, Status: "active", Text: "Prior user input"},
		{ID: "still-pending", AgentID: root.ID, Status: "pending", Text: "Next user input"},
		{ID: "child-queued", AgentID: child.ID, Status: "queued", Text: "Old coordination"},
		{ID: "dispatching", AgentID: root.ID, Status: "active", AwaitingCodex: true},
	}
	message := domain.Message{
		ID: inputs[0].ID, AgentID: root.ID, Role: "user", Content: inputs[0].Text,
	}
	writes := []ResourceWrite{
		{Kind: "agent", ID: root.ID, Value: root},
		{Kind: "agent", ID: child.ID, Value: child},
		{Kind: "message", ID: message.ID, Parent: root.ID, Value: message},
	}
	for _, input := range inputs {
		writes = append(writes, ResourceWrite{Kind: "agent_input", ID: input.ID, Parent: input.AgentID, Value: input})
	}
	if err := store.SaveResources(writes); err != nil {
		t.Fatal(err)
	}
	if err := store.MarkCodexTurnStarting(t.Context(), root.ID); err != nil {
		t.Fatal(err)
	}
	preparing := domain.AgentInput{ID: "preparing-workspace", AgentID: root.ID, Status: "active", AwaitingCodex: true}
	if err := store.Save("agent_input", preparing.ID, root.ID, preparing); err != nil {
		t.Fatal(err)
	}
	if err := store.CloseInterruptedCodexWork(); err != nil {
		t.Fatal(err)
	}
	pending, err := store.RecoverableAgentInputs(root.ID)
	if err != nil || len(pending) != 2 || pending[0].ID != inputs[1].ID || pending[0].Status != "pending" ||
		pending[1].ID != preparing.ID || pending[1].Status != "active" || !pending[1].AwaitingCodex {
		t.Fatalf("unexpected root inputs after cutover: %v %v", pending, err)
	}
	left, err := store.AgentInputs(child.ID)
	if err != nil || len(left) != 0 {
		t.Fatalf("legacy work was left runnable: %v %v", left, err)
	}
	agents, err := store.AgentsForRecovery()
	if err != nil || len(agents) != 1 || agents[0]["id"] != root.ID {
		t.Fatalf("wrong recovery targets: %v %v", agents, err)
	}
	history, err := store.MessageHistory(t.Context(), root.ID)
	if err != nil || len(history) != 1 || history[0].Content != inputs[0].Text {
		t.Fatalf("old message was lost: %v %v", history, err)
	}
}
