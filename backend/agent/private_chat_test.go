package agent

import (
	"archive/tar"
	"context"
	"errors"
	"io"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/codextest"
	"github.com/lklehnert/zentrale/providers"
)

func TestPrivatePolicyAndIsolation(t *testing.T) {
	engine, _ := testEngine(t, providers.New())
	user := addTestChatUser(t, engine, "private-chat")
	if _, err := engine.OpenPrivateChat(t.Context(), user); err != ErrPrivateModelMissing {
		t.Fatalf("normal model inherited: %v", err)
	}
	settings := PrivateChatSettings{Model: domain.ModelChoice{ProviderID: "approver-provider", ModelID: "test"}, SearchProvider: "tinfoil"}
	if _, err := engine.SavePrivateChatSettings(settings, "private-search"); err != nil {
		t.Fatal(err)
	}
	settings.SearchProvider = "parallel"
	if _, err := engine.SavePrivateChatSettings(settings, ""); err == nil {
		t.Fatal("wrong provider key reused")
	}
	if _, err := engine.OpenPrivateChat(t.Context(), user); err != ErrVPNRequired {
		t.Fatal("private session started without a tunnel", err)
	}
	settings.SearchProvider = "auto"
	if _, err := engine.SavePrivateChatSettings(settings, "bad"); err == nil {
		t.Fatal("automatic search allowed")
	}
	engine.acquireVPN = func() (func(), error) { return func() {}, nil }
	chat, err := engine.OpenPrivateChat(t.Context(), user)
	if err != nil {
		t.Fatal(err)
	}
	defer chat.Close()
	if chat.cfg.Model.ProviderID != "approver-provider" || len(chat.tools()) != 2 || chat.web.TinfoilKey != "private-search" || chat.web.ParallelKey != "" {
		t.Fatal("wrong private policy")
	}
	if _, err := chat.tool(t.Context(), "share_search", nil, nil); err == nil {
		t.Fatal("persistent tool available")
	}
	chat.inputs["id"] = PrivateFile{Name: "data.txt", Data: []byte("only here")}
	r, err := chat.attachments([]any{"id"})
	if err != nil {
		t.Fatal(err)
	}
	tr := tar.NewReader(r)
	header, err := tr.Next()
	if err != nil || header.Name != "id/data.txt" {
		t.Fatal(header, err)
	}
	if data, err := io.ReadAll(tr); err != nil || string(data) != "only here" {
		t.Fatal(err)
	}
	settings.SearchProvider = "off"
	if _, err := engine.SavePrivateChatSettings(settings, ""); err != nil {
		t.Fatal(err)
	}
	other, err := engine.OpenPrivateChat(t.Context(), user)
	if err != nil {
		t.Fatal(err)
	}
	defer other.Close()
	if _, err := other.attachments([]any{"id"}); err == nil || other.scope == chat.scope || other.directory == chat.directory || len(other.tools()) != 0 {
		t.Fatal("sessions shared data or inherited tools")
	}
	inbox := NewPrivateInbox()
	inbox.Submit("1", "secret", nil)
	if _, err := chat.Ask(t.Context(), inbox, func(PrivateUpdate) {}); err == nil {
		t.Fatal("stale session permitted")
	}
	chat.Close()
	if len(chat.inputs) != 0 {
		t.Fatal("input not released")
	}
}

func TestPrivateDisplayClosesWithItsTurn(t *testing.T) {
	var d privateDisplay
	var events []PrivateUpdate
	receive := func(event PrivateUpdate) { events = append(events, event) }
	detach := d.attach("thread", receive)
	if write, _ := d.begin("sibling"); write != nil {
		t.Fatal("sibling preview")
	}
	old, discard := d.begin("thread")
	old("draft")
	detach()
	defer d.attach("thread", receive)()
	write, closeDisplay := d.begin("thread")
	old("expired")
	discard()
	write("new")
	closeDisplay()
	if len(events) != 3 || events[1].Text != "new" || events[0].ID == events[1].ID || events[2].Type != "discard" || events[2].ID != events[1].ID {
		t.Fatal(events)
	}
}

func TestPrivateRedPillStream(t *testing.T) {
	seen := codextest.RedPill(t, true)
	t.Setenv("TMPDIR", "/dev/shm")
	engine, _ := testEngine(t, providers.New())
	user := addTestChatUser(t, engine, "private-stream")
	engine.acquireVPN = func() (func(), error) { return func() {}, nil }
	if err := engine.Store.Patch("provider", "main-provider", map[string]any{"kind": "redpill", "credential": "fixture"}); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.SavePrivateChatSettings(PrivateChatSettings{Model: domain.ModelChoice{ProviderID: "main-provider", ModelID: "test"}, SearchProvider: "off"}, ""); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
	defer cancel()
	chat, err := engine.OpenPrivateChat(ctx, user)
	if err != nil {
		t.Fatal(err)
	}
	defer chat.Close()
	inbox := NewPrivateInbox()
	inbox.Submit("1", "synthetic question", nil)
	id := ""
	var discarded atomic.Bool
	verified := false
	answer, err := chat.Ask(ctx, inbox, func(u PrivateUpdate) {
		switch u.Type {
		case "preview":
			id = u.ID
			seen(u.Text)
		case "discard":
			discarded.Store(u.ID != "" && u.ID == id)
		case "message":
			verified = discarded.Load() && u.Text == "verified result"
		case "retry":
			t.Error("private preview failed")
			cancel()
		}
	})
	if err != nil || !verified || answer != "verified result" {
		t.Fatal(err, verified, discarded.Load())
	}
}

func TestPrivateNativeCodex(t *testing.T) {
	t.Setenv("TMPDIR", "/dev/shm")
	engine, _ := testEngine(t, providers.New())
	user := addTestChatUser(t, engine, "private-native")
	useCodexTestProvider(t, engine, providerFunction(func(_ context.Context, req providers.Request) (providers.Result, error) {
		for _, tool := range req.Tools {
			if strings.Contains(tool.Name, "web_") || tool.Name == "run_code" {
				t.Errorf("unexpected tool %s", tool.Name)
			}
		}
		if strings.Contains(JSON(req.Messages), "second question") {
			if !strings.Contains(JSON(req.Messages), "first private marker") {
				t.Error("lost private history")
			}
			return providers.Result{Text: "second answer"}, nil
		}
		return providers.Result{Text: "first answer"}, nil
	}))
	if _, err := engine.SavePrivateChatSettings(PrivateChatSettings{Model: domain.ModelChoice{ProviderID: "main-provider", ModelID: "test"}, SearchProvider: "off"}, ""); err != nil {
		t.Fatal(err)
	}
	engine.acquireVPN = func() (func(), error) { return func() {}, nil }
	chat, err := engine.OpenPrivateChat(t.Context(), user)
	if err != nil {
		t.Fatal(err)
	}
	defer chat.Close()
	for _, pair := range [][2]string{{"first private marker", "first answer"}, {"second question", "second answer"}} {
		inbox := NewPrivateInbox()
		inbox.Submit("1", pair[0], nil)
		answer, err := chat.Ask(t.Context(), inbox, func(PrivateUpdate) {})
		if err != nil || answer != pair[1] {
			t.Fatalf("private answer %q: %v", answer, err)
		}
	}
	chat.Close()
	rows, err := engine.Store.UserConversations(user, "", 10, 0, []string{"id"}, nil)
	if err != nil || len(rows) != 0 {
		t.Fatal("private chat persisted", rows, err)
	}
}

func TestPrivateNativeRecovery(t *testing.T) {
	t.Setenv("TMPDIR", "/dev/shm")
	engine, _ := testEngine(t, providers.New())
	user := addTestChatUser(t, engine, "private-retry")
	var requests atomic.Int32
	var delays []time.Duration
	engine.retryWait = func(delay time.Duration) <-chan time.Time {
		delays = append(delays, delay)
		if len(delays) == 1 {
			return time.After(time.Millisecond)
		}
		return nil // Only a steering input or cancellation can wake these waits.
	}
	useCodexTestProvider(t, engine, providerFunction(func(_ context.Context, req providers.Request) (providers.Result, error) {
		last := req.Messages[len(req.Messages)-1].Content
		switch requests.Add(1) {
		case 1:
			if !strings.Contains(last, "original marker") {
				t.Error("missing original prompt")
			}
		case 2:
			if !strings.Contains(last, continuationInstruction) || !strings.Contains(last, "original marker") {
				t.Error("missing continuation context")
			}
		case 3:
			if !strings.Contains(last, "updated direction") || strings.Contains(last, continuationInstruction) {
				t.Error("steering did not take priority")
			}
			return providers.Result{Text: "recovered"}, nil
		case 4:
		default:
			t.Error("replayed a cancelled turn")
		}
		return providers.Result{}, errors.New("unclassified provider error")
	}))
	engine.acquireVPN = func() (func(), error) { return func() {}, nil }
	if _, err := engine.SavePrivateChatSettings(PrivateChatSettings{Model: domain.ModelChoice{ProviderID: "main-provider", ModelID: "test"}, SearchProvider: "off"}, ""); err != nil {
		t.Fatal(err)
	}
	chat, err := engine.OpenPrivateChat(t.Context(), user)
	if err != nil {
		t.Fatal(err)
	}
	defer chat.Close()
	in := NewPrivateInbox()
	in.Submit("a", "original marker", nil)
	ctx, cancel := context.WithTimeout(t.Context(), 18*time.Second)
	defer cancel()
	var accepted []string
	retries := 0
	answer, err := chat.Ask(ctx, in, func(frame PrivateUpdate) {
		switch frame.Type {
		case "accepted":
			accepted = append(accepted, frame.ID)
		case "retry":
			retries++
			if retries == 2 {
				in.Submit("b", "updated direction", nil)
			}
		}
	})
	if err != nil || answer != "recovered" || !slices.Equal(accepted, []string{"a", "b"}) || !slices.Equal(delays, []time.Duration{time.Second, 5 * time.Second}) || in.Pending() {
		t.Fatalf("answer=%q err=%v accepted=%v delays=%v", answer, err, accepted, delays)
	}
	in.Submit("c", "cancel during wait", nil)
	_, err = chat.Ask(ctx, in, func(frame PrivateUpdate) {
		if frame.Type == "retry" {
			cancel()
		}
	})
	if !errors.Is(err, context.Canceled) || requests.Load() != 4 || len(delays) != 3 || delays[2] != time.Second {
		t.Fatal("cancel failed", err, delays)
	}
	for _, kind := range []string{"agent_input", "message", "agent_run", "goal", "job"} {
		rows, err := engine.Store.List(kind, nil, 10, 0)
		if err != nil || len(rows) != 0 {
			t.Fatal("private retry wrote durable history", kind, err)
		}
	}
}

func TestPrivateInboxOnlyWakesForPendingMessages(t *testing.T) {
	in := NewPrivateInbox()
	in.Submit("1", "one", nil)
	in.Submit("2", "two", nil)
	<-in.wake
	in.remove()
	select {
	case <-in.wake:
	default:
		t.Fatal("second instruction lost its wakeup")
	}
	in.Submit("3", "three", nil)
	in.remove()
	in.remove()
	select {
	case <-in.wake:
		t.Fatal("consumed prompts wake the next retry")
	default:
	}
}

func TestPrivateInboxLimitsAndToolFrames(t *testing.T) {
	in := NewPrivateInbox()
	if in.Submit("x", " ", nil) || in.Submit("x", strings.Repeat("ü", 32001), nil) {
		t.Fatal("invalid input admitted")
	}
	for range 16 {
		if !in.Submit("x", "question", nil) {
			t.Fatal("missing room")
		}
	}
	if in.Submit("x", "extra", nil) {
		t.Fatal("unbounded inbox")
	}
	first, _ := in.next()
	again, _ := in.next()
	if first.token == "" || first.token != again.token {
		t.Fatal("an unclaimed message changed")
	}
	in.remove()
	next, _ := in.next()
	if next.token == first.token {
		t.Fatal("message was replayed")
	}
	var chat PrivateChat
	var frames []PrivateUpdate
	var used int
	_, ok := chat.callTool(t.Context(), "run_code", map[string]any{"command": strings.Repeat("z", 150000)}, &used, func(f PrivateUpdate) { frames = append(frames, f) })
	if ok || len(frames) != 2 || frames[0].ID != frames[1].ID || len(frames[0].Activity.Arguments) > 128 || strings.Contains(frames[1].Activity.Content, "disabled") {
		t.Fatal("private tool output not bounded or not sanitized")
	}
}

func TestEphemeralGitKeysAndGrantsAreSessionLocal(t *testing.T) {
	one := PrivateChat{ctx: t.Context(), VMEnabled: true}
	two := PrivateChat{ctx: t.Context(), VMEnabled: true}
	key, err := one.SSHAccess(false)
	if err != nil || !strings.HasPrefix(key.PublicKey, "ssh-mldsa44-ed25519 ") || key.CompatiblePublicKey != "" {
		t.Fatal("no session key", err)
	}
	if repeated, err := one.SSHAccess(false); err != nil || key != repeated {
		t.Fatal("unstable session key", err)
	}
	if other, err := two.SSHAccess(false); err != nil || key == other {
		t.Fatal("session identity leaked", err)
	}
	compatible, err := one.SSHAccess(true)
	if err != nil || key.PublicKey != compatible.PublicKey || !strings.HasPrefix(compatible.CompatiblePublicKey, "ecdsa-sha2-nistp521 ") {
		t.Fatal("compatible key did not preserve the primary identity", err)
	}
	if repeated, err := one.SSHAccess(false); err != nil || repeated != compatible {
		t.Fatal("compatible key was lost", err)
	}
	if other, err := two.SSHAccess(true); err != nil || other.CompatiblePublicKey == compatible.CompatiblePublicKey {
		t.Fatal("sessions share a compatible key", err)
	}
	const repo = "git@example.org:org/project.git"
	if sources, err := one.EditRepository(repo, false, false); err != nil || len(sources) != 1 || !sources[0].ReadOnly {
		t.Fatal(sources, err)
	}
	address := agentSSHAddress{user: "git", host: "example.org", port: "22"}
	if _, _, err := two.git.access(repo, address, "", false); err == nil {
		t.Fatal("another private chat inherited a grant")
	}
	if _, _, err := one.git.access(repo, address, "", true); err == nil {
		t.Fatal("private read-only grant allowed a push")
	}
	if _, _, err := one.git.access(repo, address, "", false); err != nil {
		t.Fatal(err)
	}
	if _, err := one.EditRepository(repo, true, false); err != nil {
		t.Fatal(err)
	}
	if _, _, err := one.git.access(repo, address, "", false); err == nil {
		t.Fatal("stale authorization")
	}
}

func TestPrivateThinkingStaysLocal(t *testing.T) {
	chat := PrivateChat{ctx: t.Context(), Levels: []string{"low", "high"}}
	if chat.SetEffort("medium") || !chat.SetEffort("low") || chat.effort != "low" || chat.cfg.Model.ReasoningLevel != "" {
		t.Fatal("invalid temporary override")
	}
}
