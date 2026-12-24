package codexproxy

import (
	"context"
	"encoding/json"
	"errors"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/providers"
)

func TestToolEndpointOnlyDispatchesItsCatalog(t *testing.T) {
	count := 0
	tools := []providers.Tool{{Name: "read", Schema: map[string]any{"type": "object", "required": []string{"path"}}}}
	handler := ToolEndpoint("test", tools, func(ctx context.Context, name string, args map[string]any) (any, error) {
		count++
		if name != "read" {
			t.Fatal("unregistered tool", name)
		}
		if args["path"] != "visible" {
			return nil, errors.New("unavailable")
		}
		return map[string]any{"count": 3}, nil
	})
	tools[0].Name = "changed"
	send := func(request, origin string, want int) string {
		t.Helper()
		r := httptest.NewRequest("POST", "/test", strings.NewReader(request))
		r.Header.Set("Accept", "application/json, text/event-stream")
		r.Header.Set("Content-Type", "application/json; charset=utf-8")
		r.Header.Set("Origin", origin)
		w := httptest.NewRecorder()
		handler.ServeHTTP(w, r)
		if w.Code != want {
			t.Fatalf("status %d instead of %d", w.Code, want)
		}
		return w.Body.String()
	}
	const header = `{"jsonrpc":"2.0","id":"a","method":`
	const read = header + `"tools/call","params":{"name":"read","arguments":{"path":"visible"}}}`
	send(read, "https://external.invalid", 403)
	send(`{"jsonrpc":"2.0","method":"notifications/initialized"}`, "", 202)
	send(`{"jsonrpc":"2.0","method":"tools/call","params":{"name":"read","arguments":{"path":"visible"}}}`, "", 400)
	listing := send(header+`"tools/list"}`, "", 200)
	if !strings.Contains(listing, `"name":"read"`) || strings.Contains(listing, "changed") {
		t.Fatal(listing)
	}
	denied := send(strings.Replace(read, "read", "changed", 1), "", 200)
	if count != 0 || !strings.Contains(denied, `"code":-32602`) {
		t.Fatal(denied, count)
	}
	var ok struct {
		ID     string
		Result struct {
			StructuredContent struct{ Count int }
			Content           []struct{ Text string }
		}
	}
	if json.Unmarshal([]byte(send(read, "", 200)), &ok) != nil || ok.ID != "a" || ok.Result.StructuredContent.Count != 3 || len(ok.Result.Content) != 1 || ok.Result.Content[0].Text != `{"count":3}` {
		t.Fatal(ok)
	}
	bad := send(strings.Replace(read, "visible", "other", 1), "", 200)
	if count != 2 || !strings.Contains(bad, `"isError":true`) || !strings.Contains(bad, "unavailable") {
		t.Fatal(bad, count)
	}
}
