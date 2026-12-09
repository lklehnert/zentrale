package agent

import (
	"context"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

func TestSideExecutorMountsProjectReadOnly(t *testing.T) {
	if runtime.GOOS != "linux" || os.Getenv("ZENTRALE_CODEX_INTEGRATION") == "" {
		t.Skip("requires Linux with unprivileged user namespaces and Bubblewrap")
	}
	bwrap, err := exec.LookPath("bwrap")
	if err != nil {
		t.Skip("Bubblewrap is unavailable")
	}
	project, scratch, storage := t.TempDir(), t.TempDir(), t.TempDir()
	file := filepath.Join(project, "value.txt")
	if err := os.WriteFile(file, []byte("project contents\n"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("/tmp/zentrale", filepath.Join(project, "scratch-link")); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(scratch, "artifact.txt"), []byte("current artifact\n"), 0600); err != nil {
		t.Fatal(err)
	}
	script := sideExecutorCommand(remote.ManagedGuestWorkspace, "/bin/sh -eu -c "+remote.Quote(`
test "$(pwd)" = /home/zentrale/project
test "$(cat value.txt)" = 'project contents'
test "$(cat scratch-link/artifact.txt)" = 'current artifact'
for path in value.txt scratch-link/artifact.txt /mnt/zentrale-storage/forbidden; do
    if (printf modified > "$path") 2>/dev/null; then exit 1; fi
done
printf private > /tmp/side-local-file
`))
	script = strings.NewReplacer(
		"/usr/bin/bwrap", remote.Quote(bwrap),
		"--ro-bind /home/zentrale/project ", "--ro-bind "+remote.Quote(project)+" ",
		"--ro-bind /tmp/zentrale ", "--ro-bind "+remote.Quote(scratch)+" ",
		"--ro-bind-try /mnt/zentrale-storage ", "--ro-bind "+remote.Quote(storage)+" ",
	).Replace(script)
	if output, err := exec.CommandContext(t.Context(), "/bin/sh", "-c", script).CombinedOutput(); err != nil {
		t.Fatalf("read-only side executor failed: %v\n%s", err, output)
	}
}

func TestSideForksNativeCodexHistoryWithoutChangingParent(t *testing.T) {
	for _, mode := range []string{"legacy", "paginated"} {
		t.Run(mode, func(t *testing.T) { testNativeSideFork(t, mode) })
	}
}

func testNativeSideFork(t *testing.T, mode string) {
	t.Helper()
	engine, root := testEngine(t, nil)
	useCodexTestProvider(t, engine, providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		history := JSON(request.Messages)
		if !strings.Contains(history, "What did") && !strings.Contains(history, "What else") {
			return providers.Result{Text: "measurement passed in the native thread"}, nil
		}
		if slices.ContainsFunc(request.Tools, func(tool providers.Tool) bool {
			return tool.Name == "exec_command" || tool.Name == "multi_agent_v1" || tool.Name == "view_image"
		}) ||
			!strings.Contains(history, "Side conversation boundary.") || !strings.Contains(history, "measurement passed in the native thread") {
			names := []string{}
			for _, tool := range request.Tools {
				names = append(names, tool.Name)
			}
			t.Errorf("side fork boundary=%t history=%t tools=%v", strings.Contains(history, "Side conversation boundary."), strings.Contains(history, "measurement passed in the native thread"), names)
		}
		if strings.Contains(history, "What else") && !strings.Contains(history, "The measurement passed.") {
			t.Error("the next question lost the child thread's answer")
		}
		return providers.Result{Text: "The measurement passed."}, nil
	}))
	config, err := engine.inferenceConfiguration(t.Context(), root)
	if err != nil {
		t.Fatal(err)
	}
	parent, err := codexproxy.StartSession(t.Context(), codexproxy.Session{
		Directory: engine.Store.CodexChatDirectory(root.ID), Provider: config.Provider, Model: config.Model,
	})
	if err != nil {
		t.Fatal(err)
	}
	defer parent.Close()
	var started struct{ Thread struct{ ID string } }
	if err := parent.Call(t.Context(), "thread/start", map[string]any{
		"environments": []string{},
		"historyMode":  mode,
		"dynamicTools": []map[string]any{codexToolSpec(providers.Tool{Name: "attachment_restore", Schema: objectSchema(nil)})},
	}, &started); err != nil {
		t.Fatal(err)
	}
	if err := parent.Turn(t.Context(), started.Thread.ID, map[string]any{"input": []map[string]string{
		{"type": "text", "text": "Record the native measurement."},
	}}, func(_ context.Context, message codexproxy.Message) error { return parent.Reject(message) }); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.Store.BindCodexThread(t.Context(), root.ID, "", datastore.CodexThread{
		ThreadID: started.Thread.ID, ProviderID: config.Provider.ID,
	}); err != nil {
		t.Fatal(err)
	}
	side, err := engine.OpenSide(t.Context(), root.ID)
	if err != nil {
		t.Fatal(err)
	}
	defer side.Close()
	if answer, err := side.Ask("What did the worker establish?", nil); err != nil || answer != "The measurement passed." {
		t.Fatal(answer, err)
	}
	child := side.threadID
	if answer, err := side.Ask("What else?", nil); err != nil || answer != "The measurement passed." || side.threadID != child {
		t.Fatal(answer, err)
	}
	params := map[string]any{"threadId": started.Thread.ID}
	turnCount := 0
	if mode == "paginated" {
		var saved struct{ Data []json.RawMessage }
		err = parent.Call(t.Context(), "thread/turns/list", params, &saved)
		turnCount = len(saved.Data)
	} else {
		var saved struct {
			Thread struct{ Turns []json.RawMessage }
		}
		params["includeTurns"] = true
		err = parent.Call(t.Context(), "thread/read", params, &saved)
		turnCount = len(saved.Thread.Turns)
	}
	if err != nil || turnCount != 1 {
		t.Fatal("side wrote to the native parent", turnCount, err)
	}
}

func TestSideCloseCancelsInferenceAndReleasesAdmission(t *testing.T) {
	started := make(chan struct{})
	engine, root := testEngine(t, nil)
	useCodexTestProvider(t, engine, providerFunction(func(ctx context.Context, _ providers.Request) (providers.Result, error) {
		close(started)
		<-ctx.Done()
		return providers.Result{}, ctx.Err()
	}))
	session, err := engine.OpenSide(context.Background(), root.ID)
	if err != nil {
		t.Fatal(err)
	}

	finished := make(chan error, 1)
	defer session.Close()
	go func() { _, err := session.Ask("What is happening?", nil); finished <- err }()
	select {
	case <-started:
	case <-time.After(5 * time.Second):
		t.Fatal("side inference did not start")
	}

	session.Close()
	session.Close()
	select {
	case err := <-finished:
		if err == nil {
			t.Fatal("canceled inference reported success")
		}
	case <-time.After(5 * time.Second):
		t.Fatal("side inference survived close")
	}

	if len(engine.sideSlots) != 0 || session.client != nil {
		t.Fatal("closed side retained admission or conversation memory")
	}
	if _, err := session.Ask("Still alive?", nil); err == nil {
		t.Fatal("closed side accepted another question")
	}
}

func TestSideSeedsLegacyFocusedHistoryWithStablePrefix(t *testing.T) {
	const recent = "The focused worker located the input."
	const later = "The worker subsequently checked the input."
	var fork string
	engine, root := testEngine(t, nil)
	useCodexTestProvider(t, engine, providerFunction(func(_ context.Context, req providers.Request) (providers.Result, error) {
		var reference string
		for _, message := range req.Messages {
			if strings.Contains(message.Content, recent) {
				reference = message.Content
				break
			}
		}
		if reference == "" || strings.Contains(reference, later) || strings.Contains(JSON(req.Messages), "PRIVATE_REASONING") {
			t.Error("side chat did not receive the frozen public history of its focused conversation")
		}
		if fork != "" && reference != fork {
			t.Error("new parent messages rewrote the side prefix")
		}
		fork = reference
		return providers.Result{Text: "Answered from the visible evidence."}, nil
	}))
	child := seedLegacyChild(t, engine, root, "Focused worker")
	if err := engine.appendMessage(child.ID, "assistant", recent, `{"encrypted_content":"PRIVATE_REASONING"}`, "", ""); err != nil {
		t.Fatal(err)
	}
	side, err := engine.OpenSide(t.Context(), child.ID)
	if err != nil {
		t.Fatal(err)
	}
	defer side.Close()
	if _, err := side.Ask("What happened initially?", nil); err != nil {
		t.Fatal(err)
	}
	if err := engine.appendMessage(child.ID, "assistant", later, "", "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err := side.Ask("What was available when we started?", nil); err != nil {
		t.Fatal(err)
	}

}

func TestSideAdmissionIsBoundedAndPrivateAgentsAreRejected(t *testing.T) {
	engine, root := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		t.Fatal("opening an empty drawer must not call a model")
		return providers.Result{}, nil
	}))
	if _, err := engine.OpenSide(context.Background(), root.ApproverID); err == nil {
		t.Fatal("private approver opened a public side conversation")
	}

	sessions := []*SideSession{}
	defer func() {
		for _, session := range sessions {
			session.Close()
		}
	}()
	for range 8 {
		session, err := engine.OpenSide(context.Background(), root.ID)
		if err != nil {
			t.Fatal(err)
		}
		sessions = append(sessions, session)
	}
	if _, err := engine.OpenSide(context.Background(), root.ID); err == nil {
		t.Fatal("unbounded side admission")
	}

	sessions[0].Close()
	replacement, err := engine.OpenSide(context.Background(), root.ID)
	if err != nil {
		t.Fatal("closed side did not free its slot", err)
	}
	replacement.Close()
}
