package webapi

import (
	"context"
	"encoding/json"
	"github.com/gorilla/websocket"
	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"
)

func TestPrivateSocketLifecycle(t *testing.T) {
	t.Setenv("TMPDIR", "/dev/shm")
	f, headers := sideFixture(t, echoProvider{})
	requireData(t, f.query(t, `mutation{savePrivateChatSettings(input:{model:{providerId:"side-provider",modelId:"model"},searchProvider:"off"}){searchProvider}}`, nil))
	address := strings.Replace(f.server.URL, "http", "ws", 1) + "/private-chat"
	for code, h := range map[int]http.Header{401: {}, 403: headers.Clone()} {
		h.Set("Origin", "https://unrelated.example")
		if c, res, err := websocket.DefaultDialer.Dial(address, h); err == nil || res == nil || res.StatusCode != code {
			t.Fatal(c, res, err)
		}
	}
	c, res, err := websocket.DefaultDialer.Dial(address, headers)
	if err != nil || res.Header.Get("Cache-Control") != "no-store" {
		t.Fatal(res, err)
	}
	defer c.Close()
	c.SetReadDeadline(time.Now().Add(15 * time.Second))
	var frame map[string]any
	if err := c.ReadJSON(&frame); err != nil || frame["model"] != "model" || frame["search"] != "off" {
		t.Fatal(frame, err)
	}
	var public string
	for _, compatible := range []bool{false, true} {
		if err := c.WriteJSON(privateRequest{Type: "ssh", Compatible: compatible}); err != nil {
			t.Fatal(err)
		}
		var reply struct {
			Type, Key, CompatiblePublicKey string
			Accepted                       bool
		}
		if err := c.ReadJSON(&reply); err != nil || reply.Type != "ssh" || !reply.Accepted ||
			!strings.HasPrefix(reply.Key, "ssh-mldsa44-ed25519 ") || compatible != (reply.CompatiblePublicKey != "") ||
			(public != "" && reply.Key != public) {
			t.Fatal("unexpected session key response", err)
		}
		public = reply.Key
	}
	for _, level := range []string{"unsupported", "low"} {
		if err := c.WriteJSON(privateRequest{Type: "thinking", Text: level}); err != nil {
			t.Fatal(err)
		}
		var reply struct {
			Type, Effort string
			Accepted     bool
		}
		if err := c.ReadJSON(&reply); err != nil || reply.Type != "thinking" || reply.Effort != level || reply.Accepted != (level == "low") {
			t.Fatal(reply, err)
		}
	}
	if current, err := f.engine.PrivateChatSettings(); err != nil || current.Model.ReasoningLevel == "low" {
		t.Fatal("temporary effort override was saved", err)
	}
	if err := c.WriteJSON(privateRequest{Type: "question", Text: "private marker"}); err != nil {
		t.Fatal(err)
	}
	for {
		if err := c.ReadJSON(&frame); err != nil || frame["type"] == "error" {
			t.Fatal(frame, err)
		}
		if frame["type"] == "done" {
			break
		}
	}
	f.engine.Close()
	if _, _, err := c.ReadMessage(); !websocket.IsCloseError(err, websocket.CloseAbnormalClosure, websocket.CloseNormalClosure) {
		t.Fatal(err)
	}
	if rows, err := f.engine.Store.UserConversations(domain.InitialUserID, "", 10, 0, []string{"id"}, nil); err != nil || len(rows) != 0 {
		t.Fatal(rows, err)
	}
}

func TestPrivateIdleOnlyUserActivityExtendsLifetime(t *testing.T) {
	f, _ := sideFixture(t, echoProvider{})
	requireData(t, f.query(t, `mutation{savePrivateChatSettings(input:{model:{providerId:"side-provider",modelId:"model"},searchProvider:"off"}){searchProvider}}`, nil))
	chat, err := f.engine.OpenPrivateChat(t.Context(), domain.InitialUserID)
	if err != nil {
		t.Fatal(err)
	}
	defer chat.Close()
	const timeout = 600 * time.Millisecond
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		up := websocket.Upgrader{}
		c, err := up.Upgrade(w, r, nil)
		if err != nil {
			t.Error(err)
			return
		}
		defer chat.Close()
		servePrivateChat(r.Context(), c, chat, func() bool { return true }, timeout)
	}))
	defer server.Close()
	c, _, err := websocket.DefaultDialer.Dial(strings.Replace(server.URL, "http", "ws", 1), nil)
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	c.SetReadDeadline(time.Now().Add(3 * time.Second))
	if _, _, err := c.ReadMessage(); err != nil {
		t.Fatal(err)
	}
	time.Sleep(timeout * 2 / 3)
	if err := c.WriteJSON(privateRequest{Type: "activity"}); err != nil {
		t.Fatal(err)
	}
	select {
	case <-chat.Done():
		t.Fatal("ignored user activity")
	case <-time.After(timeout * 2 / 3):
	}
	ticker := time.NewTicker(40 * time.Millisecond)
	defer ticker.Stop()
	deadline := time.After(timeout)
	for {
		select {
		case <-chat.Done():
			return
		case <-deadline:
			t.Fatal("pongs kept chat alive")
		case <-ticker.C:
			_ = c.WriteControl(websocket.PongMessage, nil, time.Now().Add(time.Second))
		}
	}
}

func TestPrivateSocketSteersActiveCodexAndReportsToolsOnlyToItsOwner(t *testing.T) {
	t.Setenv("TMPDIR", "/dev/shm")
	started, release := make(chan struct{}), make(chan struct{})
	var first, once sync.Once
	unblock := func() { once.Do(func() { close(release) }) }
	const steer = "private direction marker"
	const answer = "answer after steering"
	f, headers := sideFixture(t, sideProvider(func(ctx context.Context, r providers.Request) (providers.Result, error) {
		var user string
		for _, m := range r.Messages {
			if m.Role == "user" {
				user += m.Content
			}
			if m.Role == "tool" && m.CallID == "private-call" {
				return providers.Result{Text: answer}, nil
			}
		}
		if strings.Contains(user, steer) {
			if strings.Count(user, steer) != 1 {
				t.Error("steering was replayed")
			}
			// The private address fails the local URL check, before any network request.
			return providers.Result{Calls: []providers.Call{{ID: "private-call", Name: "web_read", Arguments: map[string]any{"url": "http://127.0.0.1/marker"}}}}, nil
		}
		first.Do(func() { close(started) })
		select {
		case <-ctx.Done():
			return providers.Result{}, ctx.Err()
		case <-release:
			return providers.Result{Text: "original answer"}, nil
		}
	}))
	defer unblock()
	requireData(t, f.query(t, `mutation{savePrivateChatSettings(input:{model:{providerId:"side-provider",modelId:"model"},searchProvider:"parallel"},searchKey:"synthetic-private-key"){searchProvider}}`, nil))
	c, _, err := websocket.DefaultDialer.Dial(strings.Replace(f.server.URL, "http", "ws", 1)+"/private-chat", headers)
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	_ = c.SetReadDeadline(time.Now().Add(25 * time.Second))
	read := func() agent.PrivateUpdate {
		t.Helper()
		var update agent.PrivateUpdate
		if err := c.ReadJSON(&update); err != nil {
			t.Fatal(err)
		}
		return update
	}
	if read().Type != "ready" {
		t.Fatal("missing ready")
	}
	send := func(kind, id, text string) {
		t.Helper()
		if err := c.WriteJSON(privateRequest{Type: kind, ID: id, Text: text}); err != nil {
			t.Fatal(err)
		}
	}
	send("question", "1", "first private question")
	select {
	case <-started:
	case <-time.After(12 * time.Second):
		t.Fatal("model request never started")
	}
	send("steer", "2", steer)
	var delivered bool
	var tools []agent.PrivateUpdate
	for {
		update := read()
		switch update.Type {
		case "accepted":
			if update.ID == "2" {
				if delivered {
					t.Fatal("duplicate steering receipt")
				}
				delivered = true
				unblock()
			}
		case "tool":
			tools = append(tools, update)
		case "rejected", "error":
			t.Fatalf("private turn failed: %s", update.Type)
		case "done":
			if !delivered || update.More || update.Text != answer {
				t.Fatal("steering did not reach the active turn")
			}
			if len(tools) != 2 || tools[0].ID == "" || tools[0].ID != tools[1].ID || tools[0].Activity.Name != "web_read" ||
				!strings.Contains(tools[0].Activity.Arguments, "/marker") || !strings.Contains(tools[0].Activity.Content, "running") ||
				!strings.Contains(tools[1].Activity.Content, "error") {
				t.Fatal("incomplete tool lifecycle", tools)
			}
			wire, _ := json.Marshal(tools)
			if strings.Contains(string(wire), "synthetic-private-key") {
				t.Fatal("credential in activity")
			}
			for _, kind := range []string{"message", "agent_input", "job", "usage"} {
				rows, err := f.engine.Store.List(kind, nil, 500, 0)
				if err != nil || len(rows) != 0 {
					t.Fatalf("unexpected durable %s: %d %v", kind, len(rows), err)
				}
			}
			return
		}
	}
}
