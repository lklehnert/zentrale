package agent

import (
	"context"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/testssh"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

type providerFunction func(context.Context, providers.Request) (providers.Result, error)

func TestFailedSSHPreparationKeepsAcceptedPromptForRetry(t *testing.T) {
	var calls atomic.Int32
	engine, record := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		calls.Add(1)
		return providers.Result{Text: "Completed", UsageKnown: true}, nil
	}))

	var project domain.Project
	if err := engine.Store.Load("project", record.ProjectID, &project); err != nil {
		t.Fatal(err)
	}

	server, err := testssh.Start()
	if err != nil {
		t.Fatal(err)
	}
	defer server.Close()

	server.RejectAuthentication(true)
	public, err := remote.DecodePublicKey(server.PublicKey)
	if err != nil {
		t.Fatal(err)
	}

	if err := engine.Store.TrustSSHKey(public); err != nil {
		t.Fatal(err)
	}

	machine, err := engine.Remote.Connector.Machine(project.MachineIDs[0])
	if err != nil {
		t.Fatal(err)
	}

	machine.Host, machine.Port = server.Host, server.Port

	if err := engine.Store.Save("machine", machine.ID, "", machine); err != nil {
		t.Fatal(err)
	}

	if err := engine.Prompt(record.ID, "Create a Python quicksort example"); err != nil {
		t.Fatal(err)
	}

	if final := waitForAgent(t, engine, record.ID); final.Status != "error" {
		t.Fatal(final)
	}

	if calls.Load() != 0 {
		t.Fatal("a failed preflight reached the model")
	}

	messages, err := engine.Store.MessageHistory(t.Context(), record.ID)
	if err != nil || len(messages) != 1 || messages[0].Role != "user" {
		t.Fatalf("failed start lost the accepted prompt: %v %v", messages, err)
	}

	server.RejectAuthentication(false)

	if err := engine.ResumeInputs(record.ID); err != nil {
		t.Fatal(err)
	}

	if final := waitForAgent(t, engine, record.ID); !strings.Contains(final.Error, "requires the built-in project MicroVM") {
		t.Fatal(final.Error)
	}

	messages, err = engine.Store.MessageHistory(t.Context(), record.ID)
	if err != nil || len(messages) != 1 || calls.Load() != 0 {
		t.Fatalf("retry duplicated the prompt or reached the model without isolation: %v %v, requests=%d", messages, err, calls.Load())
	}
}

func (complete providerFunction) Complete(ctx context.Context, request providers.Request) (providers.Result, error) {
	return complete(ctx, request)
}

func newTestEngine(store *datastore.Instance, provider providers.Client) (*Engine, error) {
	// Recovery can resume turns before the constructor returns. Configure the
	// test SSH transport before starting any recovery work.
	manager := remote.NewManager(&remote.Connector{Store: store, NativeSessionsForTests: true})
	return newEngine(store, provider, manager)
}

func testEngine(t *testing.T, provider providers.Client) (*Engine, domain.Agent) {
	t.Helper()
	store, err := datastore.Open("")
	if err != nil {
		t.Fatal(err)
	}

	t.Cleanup(func() { _ = store.Close() })

	for _, id := range []string{"main-provider", "approver-provider"} {
		configuration := domain.Provider{
			ID:   id,
			Kind: "openai",
			Name: id,
		}
		if err := store.Save("provider", id, "", configuration); err != nil {
			t.Fatal(err)
		}

		model := domain.LanguageModel{
			ID:            "test",
			ProviderID:    id,
			Name:          "Test",
			ContextWindow: 128000,
			PricesKnown:   true,
			InputPrice:    1,
			OutputPrice:   2,
			CachedPrice:   0.1,
		}
		if err := store.Save("model", modelResourceID(id, model.ID), id, model); err != nil {
			t.Fatal(err)
		}
	}

	defaults := domain.ModelDefaults{
		Main:     domain.ModelChoice{ProviderID: "main-provider", ModelID: "test"},
		Approver: domain.ModelChoice{ProviderID: "approver-provider", ModelID: "test"},
	}
	if err := store.SetSetting("model_defaults", JSON(defaults)); err != nil {
		t.Fatal(err)
	}

	sshServer, err := testssh.Start()
	if err != nil {
		t.Fatal(err)
	}

	t.Cleanup(sshServer.Close)
	key, err := store.GenerateSSHKey()
	if err != nil {
		t.Fatal(err)
	}

	public, err := remote.DecodePublicKey(sshServer.PublicKey)
	if err != nil {
		t.Fatal(err)
	}

	if err := store.TrustSSHKey(public); err != nil {
		t.Fatal(err)
	}

	machine := domain.Machine{
		ID:      "test-worker",
		Name:    "Test worker",
		Host:    sshServer.Host,
		Port:    sshServer.Port,
		User:    "developer",
		KeyID:   key.ID,
		Sandbox: "none",
	}
	if err := store.Save("machine", machine.ID, "", machine); err != nil {
		t.Fatal(err)
	}

	project := domain.Project{
		ID:        "project",
		Name:      "Project",
		Directory: "/srv/projects/test",
		MachineIDs: []string{
			machine.ID,
		},
	}
	if err := store.Save("project", project.ID, "", project); err != nil {
		t.Fatal(err)
	}

	engine, err := newTestEngine(store, provider)
	if err != nil {
		t.Fatal(err)
	}

	t.Cleanup(engine.Close)
	mainAgent, err := createTestAgent(engine, "project", "Main", "main-provider")
	if err != nil {
		t.Fatal(err)
	}

	return engine, seedLegacyReviewer(t, engine, mainAgent, defaults.Approver)
}

// Archive fixtures exercise cleanup and inspection of records that predate
// Codex. Production creation now publishes only the conversation itself.
func seedLegacyReviewer(t *testing.T, engine *Engine, record domain.Agent, model domain.ModelChoice) domain.Agent {
	t.Helper()
	record.ApproverID = NewID()
	reviewer := domain.Agent{
		ID: record.ApproverID, ProjectID: record.ProjectID, ParentID: record.ID,
		ChatOwnerID: record.ChatOwnerID, TaskWorktreeID: record.TaskWorktreeID,
		Name: "Archived reviewer", Role: "approver", Status: "idle",
		ProviderID: model.ProviderID, ModelID: model.ModelID, ReasoningLevel: model.ReasoningLevel,
	}
	if err := engine.saveAgent(reviewer); err != nil {
		t.Fatal(err)
	}
	if err := engine.saveAgent(record); err != nil {
		t.Fatal(err)
	}
	return record
}

func seedLegacyChild(t *testing.T, engine *Engine, parent domain.Agent, name string) domain.Agent {
	t.Helper()
	record := domain.Agent{
		ID: NewID(), ProjectID: parent.ProjectID, ParentID: parent.ID,
		ApproverID: parent.ApproverID, TaskWorktreeID: parent.TaskWorktreeID,
		Name: name, Role: "subagent", Status: "idle",
		ProviderID: parent.ProviderID, ModelID: parent.ModelID, ReasoningLevel: parent.ReasoningLevel,
	}
	if err := engine.saveAgent(record); err != nil {
		t.Fatal(err)
	}
	return record
}

func waitForAgent(t *testing.T, engine *Engine, agentID string) domain.Agent {
	t.Helper()
	// This is a hang guard, not a latency assertion. Multi-turn SSH/DB fixtures
	// also run under CPU emulation; give every agent flow the same finite budget.
	timeout := time.NewTimer(30 * time.Second)
	defer timeout.Stop()

	updates, unsubscribe := engine.Subscribe()
	defer unsubscribe()

	for {
		var record domain.Agent
		if err := engine.Store.Load("agent", agentID, &record); err != nil {
			t.Fatal(err)
		}

		if record.Status != "running" {
			return record
		}

		select {
		case <-updates:
		case <-timeout.C:
			t.Fatal("agent did not finish")
		}
	}
}

func createTestAgent(engine *Engine, projectID, name, providerID string) (domain.Agent, error) {
	return engine.CreateProjectTaskFor("", projectID, name, domain.ModelChoice{ProviderID: providerID}, ProjectTaskOptions{})
}

func TestInspectJobGroup(t *testing.T) {
	engine, mainAgent := testEngine(t, nil)
	job := domain.Job{ID: "job", AgentID: mainAgent.ID, Status: "running"}
	if err := engine.Store.Save("job", job.ID, mainAgent.ID, job); err != nil {
		t.Fatal(err)
	}
	engine.mu.Lock()
	engine.jobs[job.ID] = &runningJob{job: job, cancel: func() {}}
	engine.mu.Unlock()

	args := map[string]any{"ids": []any{job.ID}}
	result, err := engine.Inspect(context.Background(), mainAgent, "job_poll", args)
	if err != nil {
		t.Fatal(err)
	}
	snapshot := result.(map[string]any)
	statuses := snapshot["jobs"].([]jobSnapshotStatus)
	if len(statuses) != 1 || statuses[0].ID != job.ID || statuses[0].Status != "running" ||
		!statuses[0].Tracked || snapshot["timedOut"] != false {
		t.Fatalf("unexpected snapshot: %#v", snapshot)
	}
	if _, err := engine.Inspect(context.Background(), domain.Agent{ID: "other"}, "job_poll", args); err == nil {
		t.Fatal("another agent could inspect the job")
	}
	args["wait_time_ms"] = 0
	if _, err := engine.Inspect(context.Background(), mainAgent, "job_poll", args); err == nil {
		t.Fatal("inspection accepted wait_time_ms")
	}
}

func TestRemovingAgentIncludesChildrenApproversAndHistory(t *testing.T) {
	engine, mainAgent := testEngine(t, nil)
	child := seedLegacyChild(t, engine, mainAgent, "Child")

	if err := engine.appendMessage(child.ID, "user", "Child history", "", "", ""); err != nil {
		t.Fatal(err)
	}

	if err := engine.Delete("agent", mainAgent.ApproverID); err == nil {
		t.Fatal("approver could be removed independently")
	}

	if err := engine.Delete("agent", mainAgent.ID); err != nil {
		t.Fatal(err)
	}

	for _, id := range []string{mainAgent.ID, mainAgent.ApproverID, child.ID, child.ApproverID} {
		var record domain.Agent
		if err := engine.Store.Load("agent", id, &record); err == nil {
			t.Fatal("orphaned agent", id)
		}

		history, err := engine.Store.MessageHistory(t.Context(), id)
		if err != nil || len(history) != 0 {
			t.Fatal("orphaned history", id, err)
		}
	}
}

// Older rows can contain provider wire data and tool identities.
func (engine *Engine) appendMessage(agentID, role, content, wire, callID, toolName string) error {
	return engine.persistMessage(domain.Message{
		ID: NewID(), AgentID: agentID, Role: role, Content: content,
		Wire: wire, CallID: callID, ToolName: toolName, CreatedAt: time.Now().UTC(),
	})
}
