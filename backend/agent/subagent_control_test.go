package agent

import (
	"context"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestDelegatedTaskRetriesAndReportsWithoutSchedulingParent(t *testing.T) {
	const task = "Check that the report has a source."
	const answer = "Verified the report's source."
	started, release := make(chan struct{}), make(chan struct{})
	defer close(release)
	var turns, reviews atomic.Int32
	engine, parent := testEngine(t, providerFunction(func(ctx context.Context, req providers.Request) (providers.Result, error) {
		if req.Config.ID == "approver-provider" {
			reviews.Add(1)
			return providers.Result{Text: `{"allowed":true,"reason":"Scoped delegation"}`}, nil
		}
		if turns.Add(1) != 1 {
			t.Error("retry or report started a second inference")
			return providers.Result{Text: "Unexpected run"}, nil
		}
		if !strings.Contains(JSON(req.Messages), task) || !strings.Contains(JSON(req.Messages), "parent_agent") {
			t.Error("child did not receive its durable delegated task")
		}
		close(started)
		select {
		case <-release:
		case <-ctx.Done():
			return providers.Result{}, ctx.Err()
		}
		return providers.Result{Text: answer}, nil
	}))
	args := map[string]any{"id": "verify-report", "name": "Verifier", "task": task, "agentType": "reviewer"}
	spawn := func(arguments map[string]any) (any, error) {
		return engine.dispatch(t.Context(), parent, providers.Call{Name: "spawn_agent", Arguments: arguments})
	}
	value, err := spawn(args)
	if err != nil {
		t.Fatal(err)
	}
	child := value.(domain.Agent)
	select {
	case <-started:
	case <-time.After(5 * time.Second):
		t.Fatal("child did not start")
	}
	retry, err := spawn(args)
	if err != nil || retry.(domain.Agent).ID != child.ID || child.ModelID != parent.ModelID ||
		child.ApproverID != parent.ApproverID || child.AgentType != "reviewer" {
		t.Fatal("retry changed child, inherited model or reviewer", retry, err)
	}
	if _, err := spawn(map[string]any{"id": "verify-report", "name": "Verifier", "task": "A new task"}); err == nil {
		t.Fatal("a spawn key was reused for a different task")
	}

	type outcome struct {
		value any
		err   error
	}
	result := make(chan outcome, 1)
	go func() {
		value, err := engine.waitForSubagents(t.Context(), parent, map[string]any{"ids": []any{child.ID}, "timeout_ms": 5000})
		result <- outcome{value, err}
	}()
	awaitSubagentWatch(t, engine, child.ID)
	release <- struct{}{}
	got := <-result
	if got.err != nil || !strings.Contains(JSON(got.value), `"status":"idle"`) || !strings.Contains(JSON(got.value), `"timedOut":false`) {
		t.Fatal("wait did not return the finished child", got.value, got.err)
	}
	history, err := engine.loadHistory(parent.ID)
	if err != nil || len(history) != 1 || history[0].Role != "event" ||
		!strings.Contains(history[0].Content, answer) || !strings.Contains(history[0].Content, child.ID) {
		t.Fatal("missing or duplicate completed report", history, err)
	}
	instructions, err := engine.ownInstructions(parent)
	if err != nil || len(instructions) != 0 || engine.AgentWorkerActive(parent.ID) || turns.Load() != 1 || reviews.Load() != 1 {
		t.Fatal("child completion ran the parent or changed the instruction record", instructions, err)
	}
	traces, err := engine.Store.RecentInferenceTraces(child.ID, 10, 0)
	if err != nil || len(traces) != 1 || traces[0]["purpose"] != "main" {
		t.Fatal("an ordinary child report incurred a duplicate completion audit", traces, err)
	}
}

func TestDelegationDuringParentApprovalOnlyInvalidatesChildGrants(t *testing.T) {
	reviewing := make(chan struct{})
	releaseReview := make(chan struct{})
	engine, parent := testEngine(t, providerFunction(func(ctx context.Context, req providers.Request) (providers.Result, error) {
		close(reviewing)
		select {
		case <-releaseReview:
			return providers.Result{Text: `{"allowed":true,"reason":"Scoped read"}`}, nil
		case <-ctx.Done():
			return providers.Result{}, ctx.Err()
		}
	}))
	defer close(releaseReview)
	child := steeringTestChild(t, engine, parent)
	sibling := steeringTestChild(t, engine, parent)
	childRevision := engine.approvalRevision(child)
	siblingRevision := engine.approvalRevision(sibling)
	engine.rememberReadGrant(child, "notes.txt", "digest", "machine", childRevision)
	engine.rememberReadGrant(sibling, "notes.txt", "digest", "machine", siblingRevision)
	result := make(chan error, 1)
	go func() {
		_, err := engine.approve(t.Context(), parent, interaction{Action: "read_file", Arguments: map[string]any{"path": "notes.txt"}})
		result <- err
	}()
	select {
	case <-reviewing:
	case <-time.After(5 * time.Second):
		t.Fatal("parent did not begin its review")
	}
	input := domain.AgentInput{
		ID: "delegation-during-review", AgentID: child.ID, ProjectID: parent.ProjectID,
		Text: "Check the revised assignment", Status: "pending", Mode: "steer", CreatedAt: time.Now().UTC(),
	}
	if err := engine.Store.Save("agent_input", input.ID, child.ID, input); err != nil {
		t.Fatal(err)
	}
	engine.configMu.Lock()
	delivered, err := engine.deliverInputs(child.ID, false)
	engine.configMu.Unlock()
	if err != nil || !delivered {
		t.Fatal("delegation was not delivered", delivered, err)
	}
	if engine.approvalRevision(child) == childRevision || engine.approvalRevision(sibling) != siblingRevision {
		t.Fatal("delegation changed the wrong approval revision")
	}
	engine.mu.Lock()
	childGrants, siblingGrants := len(engine.grants[child.ID]), len(engine.grants[sibling.ID])
	engine.mu.Unlock()
	if childGrants != 0 || siblingGrants != 1 {
		t.Fatal("delegation cleared the wrong existing grants", childGrants, siblingGrants)
	}
	releaseReview <- struct{}{}
	if err := <-result; err != nil {
		t.Fatal("unrelated delegation interrupted a valid parent approval", err)
	}
}

func TestSubagentResumeKeepsTheTaskAndPreservesAUserPause(t *testing.T) {
	started := make(chan struct{})
	var runs atomic.Int32
	engine, parent := testEngine(t, providerFunction(func(ctx context.Context, req providers.Request) (providers.Result, error) {
		if req.Config.ID == "approver-provider" {
			return providers.Result{Text: `{"allowed":true,"reason":"Scoped subagent operation"}`}, nil
		}
		if !strings.Contains(JSON(req.Messages), "Check the existing report") {
			t.Error("the resumed subagent lost its existing assignment")
		}
		if runs.Add(1) == 1 {
			close(started)
			<-ctx.Done()
			return providers.Result{}, ctx.Err()
		}
		return providers.Result{Text: "The report is verified."}, nil
	}))
	call := func(name string, args map[string]any) (any, error) {
		return engine.dispatch(t.Context(), parent, providers.Call{Name: name, Arguments: args})
	}
	spawned, err := call("spawn_agent", map[string]any{"name": "Review", "id": "review", "task": "Check the existing report"})
	if err != nil {
		t.Fatal(err)
	}
	child := spawned.(domain.Agent)
	select {
	case <-started:
	case <-time.After(5 * time.Second):
		t.Fatal("delegated task did not start")
	}
	args := map[string]any{"agentId": child.ID}
	if _, err := call("close_agent", args); err != nil {
		t.Fatal(err)
	}
	if stopped := waitForAgent(t, engine, child.ID); stopped.Status != "stopped" {
		t.Fatal("child did not stop", stopped.Status)
	}
	if value, err := call("resume_agent", args); err != nil || !strings.Contains(JSON(value), `"resumeRequested":true`) {
		t.Fatal("parent could not resume its own stopped child", value, err)
	}
	if resumed := waitForAgent(t, engine, child.ID); resumed.Status != "idle" || runs.Load() != 2 {
		t.Fatal("resumed task did not finish once", resumed.Status, runs.Load())
	}
	instructions, err := engine.ownInstructions(child)
	if err != nil || len(instructions) != 1 {
		t.Fatal("resume duplicated the delegated input", instructions, err)
	}
	blocked := steeringTestChild(t, engine, parent)
	if err := engine.Stop(blocked.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := call("close_agent", map[string]any{"agentId": blocked.ID}); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"resume_agent", "steer_agent"} {
		if _, err := call(name, map[string]any{"agentId": blocked.ID, "id": "keep-going", "text": "Continue"}); err == nil || !strings.Contains(err.Error(), "user paused") {
			t.Fatal("parent overrode a user pause", name, err)
		}
	}
	if _, err := engine.steerChildAgent(parent, map[string]any{"agentId": blocked.ID, "id": "direct-steer", "text": "Continue"}); err == nil {
		t.Fatal("durable input admitted an assignment for a user-paused child")
	}
	stop, err := engine.agentStop(blocked.ID)
	if err != nil || !stop.Requested || stop.ByParent || engine.AgentWorkerActive(blocked.ID) {
		t.Fatal("the user stop receipt lost its provenance", stop, err)
	}
}

func TestReadOnlySubagentHasScopedToolsAndOptionalBoundedParentContext(t *testing.T) {
	const evidence = "Evidence visible to the parent."
	var turns atomic.Int32
	engine, parent := testEngine(t, providerFunction(func(_ context.Context, req providers.Request) (providers.Result, error) {
		turns.Add(1)
		encoded := JSON(req.Messages)
		if !strings.Contains(encoded, evidence) || !strings.Contains(encoded, "inherited_parent_context") ||
			strings.Contains(encoded, "PRIVATE_WIRE") || !strings.Contains(req.System, "read-only project subagent") {
			t.Error("explorer lacks bounded public parent history or is using the full worker prompt")
		}
		for _, tool := range req.Tools {
			if tool.Name == "exec_command" || tool.Name == "apply_patch" || tool.Name == "spawn_agent" {
				t.Error("the explorer was advertised a mutating tool", tool.Name)
			}
		}
		return providers.Result{Text: "Here is the observation."}, nil
	}))
	if err := engine.appendMessage(parent.ID, "assistant", evidence, `{"encrypted_content":"PRIVATE_WIRE"}`, "", ""); err != nil {
		t.Fatal(err)
	}
	value, err := engine.spawn(parent, map[string]any{
		"id": "contextual-read", "name": "Explorer", "task": "Check the observation", "agentType": "explorer", "forkContext": true,
	})
	if err != nil {
		t.Fatal(err)
	}
	child := value.(domain.Agent)
	if finished := waitForAgent(t, engine, child.ID); finished.Status != "idle" || turns.Load() != 1 {
		t.Fatal(finished, turns.Load())
	}
	for _, call := range []providers.Call{
		{Name: "exec_command", Arguments: map[string]any{"cmd": "echo unwanted", "timeout_ms": 1000}},
		{Name: "harness", Arguments: map[string]any{"action": "apply_patch", "arguments": `{"input":"*** Begin Patch\n*** Add File: file\n+unexpected\n*** End Patch"}`}},
		codeModeCall("exec", map[string]any{"command": "echo unwanted", "timeout_ms": 1000}),
	} {
		if _, err := engine.dispatch(t.Context(), child, call); err == nil || !strings.Contains(err.Error(), "read-only subagent") {
			t.Fatal("read-only boundary was bypassed", call.Name, err)
		}
	}
}

func TestSubagentAdmissionBoundsNewWorkWithoutLeavingAnOrphan(t *testing.T) {
	engine, parent := testEngine(t, nil)
	for range maxActiveSubagents {
		child := steeringTestChild(t, engine, parent)
		if err := engine.patchAgent(child.ID, map[string]any{"status": "running"}); err != nil {
			t.Fatal(err)
		}
	}
	args := map[string]any{"name": "Over budget", "task": "Review a file", "id": "bounded"}
	if _, err := engine.spawn(parent, args); err == nil || !strings.Contains(err.Error(), "already active") {
		t.Fatal("spawn went beyond the active family limit", err)
	}
	children, err := engine.Store.DirectSubagents(t.Context(), parent.ID, parent.ProjectID, 50, 0)
	if err != nil || len(children) != maxActiveSubagents {
		t.Fatal("a rejected spawn left an orphan", children, err)
	}
}

func awaitSubagentWatch(t *testing.T, engine *Engine, childID string) {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		engine.mu.Lock()
		registered := len(engine.subagentWatches[childID]) > 0
		engine.mu.Unlock()
		if registered {
			return
		}
		time.Sleep(time.Millisecond)
	}
	t.Fatal("wait did not subscribe to child status")
}

func TestSubagentWaitScopesTargetsAndRespondsToSteering(t *testing.T) {
	engine, parent := testEngine(t, nil)
	child := steeringTestChild(t, engine, parent)
	if err := engine.patchAgent(child.ID, map[string]any{"status": "running"}); err != nil {
		t.Fatal(err)
	}
	list, err := engine.listSubagents(t.Context(), parent, nil)
	if err != nil || !strings.Contains(JSON(list), child.ID) || strings.Contains(JSON(list), parent.ApproverID) {
		t.Fatal("list omitted a child or exposed a non-child", list, err)
	}
	if _, err := engine.waitForSubagents(t.Context(), parent, map[string]any{"ids": []any{parent.ApproverID}}); err == nil {
		t.Fatal("wait accepted the shared approver")
	}
	if _, err := engine.closeSubagent(child, map[string]any{"agentId": parent.ID}); err == nil {
		t.Fatal("subagent could stop its parent")
	}
	wake := make(chan struct{}, 1)
	engine.mu.Lock()
	engine.wake[parent.ID] = wake
	engine.mu.Unlock()
	outcomes := make(chan any, 1)
	go func() {
		result, err := engine.waitForSubagents(t.Context(), parent, map[string]any{"ids": []any{child.ID}, "timeout_ms": 5000})
		if err != nil {
			t.Error(err)
		}
		outcomes <- result
	}()
	awaitSubagentWatch(t, engine, child.ID)
	wake <- struct{}{}
	if got := <-outcomes; !strings.Contains(JSON(got), `"interrupted":true`) {
		t.Fatal("steering did not interrupt the wait", got)
	}
	result, err := engine.closeSubagent(parent, map[string]any{"agentId": child.ID})
	if err != nil || !strings.Contains(JSON(result), `"stopRequested":true`) {
		t.Fatal("close did not register a stop", result, err)
	}
	if child, err := engine.directSubagent(parent, child.ID); err != nil || child.Status != "stopped" {
		t.Fatal("closed child's history and terminal state should remain available", child, err)
	}
}

func TestSubagentWaitAllReusesOneModelRoundAndSurfacesBlockers(t *testing.T) {
	engine, parent := testEngine(t, nil)
	first := steeringTestChild(t, engine, parent)
	second := steeringTestChild(t, engine, parent)
	for childID, status := range map[string]string{first.ID: "idle", second.ID: "running"} {
		if err := engine.patchAgent(childID, map[string]any{"status": status}); err != nil {
			t.Fatal(err)
		}
	}
	ids := []any{first.ID, second.ID}
	anyResult, err := engine.waitForSubagents(t.Context(), parent, map[string]any{"ids": ids, "timeout_ms": 100})
	if err != nil || !strings.Contains(JSON(anyResult), `"timedOut":false`) {
		t.Fatal("an ordinary wait missed an already completed child", anyResult, err)
	}
	type outcome struct {
		value any
		err   error
	}
	for _, status := range []string{"idle", "waiting"} {
		t.Run(status, func(t *testing.T) {
			if err := engine.patchAgent(second.ID, map[string]any{"status": "running"}); err != nil {
				t.Fatal(err)
			}
			ctx, cancel := context.WithCancel(t.Context())
			defer cancel()
			outcomes := make(chan outcome, 1)
			go func() {
				result, err := engine.waitForSubagents(ctx, parent, map[string]any{"ids": ids, "waitFor": "all", "timeout_ms": 10000})
				outcomes <- outcome{result, err}
			}()
			awaitSubagentWatch(t, engine, second.ID)
			select {
			case early := <-outcomes:
				t.Fatal("group wait returned before the outstanding child", early)
			default:
			}
			if err := engine.patchAgent(second.ID, map[string]any{"status": status}); err != nil {
				t.Fatal(err)
			}
			select {
			case result := <-outcomes:
				if result.err != nil || !strings.Contains(JSON(result.value), `"timedOut":false`) ||
					!strings.Contains(JSON(result.value), `"status":"`+status+`"`) {
					t.Fatal("group wait missed completion or a blocker", result)
				}
			case <-time.After(5 * time.Second):
				t.Fatal("group wait received no status transition")
			}
		})
	}
}

func TestSubagentReportCommittedBeforeWaitIsDeliveredWithoutStartingAParent(t *testing.T) {
	engine, parent := testEngine(t, nil)
	child := steeringTestChild(t, engine, parent)
	if err := engine.patchAgent(child.ID, map[string]any{"status": "running"}); err != nil {
		t.Fatal(err)
	}
	// A real main worker can be sampling when the child report commits.
	engine.mu.Lock()
	engine.running[parent.ID] = func() {}
	engine.mu.Unlock()
	defer engine.removeWorker(parent.ID)

	args := map[string]any{"id": "early-evidence", "text": "The input is in the second file."}
	first, err := engine.reportToParent(child, args)
	if err != nil {
		t.Fatal(err)
	}
	second, err := engine.reportToParent(child, args)
	if err != nil || JSON(second) != JSON(first) {
		t.Fatal("retry changed the persisted report", second, err)
	}
	result, err := engine.waitForSubagents(t.Context(), parent, map[string]any{"ids": []any{child.ID}, "timeout_ms": 50})
	messageID := first.(map[string]string)["messageId"]
	if err != nil || !strings.Contains(JSON(result), messageID) || !strings.Contains(JSON(result), `"timedOut":false`) {
		t.Fatal("wait missed a committed report", result, err)
	}
	messages, err := engine.loadHistory(parent.ID)
	if err != nil || len(messages) != 1 || messages[0].Role != "event" || messages[0].ID != messageID ||
		engine.inputRevisions[parent.ID] != 0 {
		t.Fatal("report affected scheduling, authority or idempotency", messages, err)
	}
}
