package webapi

import (
	"github.com/gorilla/websocket"
	"github.com/lklehnert/zentrale/domain"
	"net/http"
	"net/http/httptest"
	"strings"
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
	if rows, err := f.engine.Store.ShortChats(domain.InitialUserID, 10, 0, []string{"id"}, nil); err != nil || len(rows) != 0 {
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
