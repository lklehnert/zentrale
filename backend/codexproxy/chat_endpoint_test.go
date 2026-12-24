package codexproxy

import (
	"context"
	"encoding/json"
	"errors"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/codextest"
	"github.com/lklehnert/zentrale/providers"
)

func TestChatBridgeRejectsUnscopedRequestsAndUnverifiedOutput(t *testing.T) {
	session := Session{Provider: domain.Provider{Kind: "redpill", Credential: "real-key"}, Model: domain.LanguageModel{ID: "one"}}
	calls := 0
	handle := chatHandler(session, "local", func(_ context.Context, provider domain.Provider, body wireObject) (wireObject, error) {
		calls++
		if provider.Credential != "real-key" || body["provider"] != nil || body["stream"] != false {
			t.Fatal("untrusted request changed the transport")
		}
		return wireObject{"choices": []any{wireObject{"message": wireObject{"content": "untrusted"}}}}, errors.New("real-key")
	})
	for _, test := range []struct {
		path, token, body string
		status            int
	}{
		{"/responses", "bad", `{}`, 401},
		{"/chat/completions", "local", `{}`, 404},
		{"/responses", "local", `{"model":"other","input":"data"}`, 403},
		{"/responses", "local", `{"model":"one","input":[{"role":"user","content":[{"type":"input_image","image_url":"https://example.com/image"}]}]}`, 400},
		{"/responses", "local", `{"model":"one","input":"data","stream":true,"provider":{"zdr":false}}`, 502},
	} {
		r := httptest.NewRequest("POST", test.path, strings.NewReader(test.body))
		r.Header.Set("Authorization", "Bearer "+test.token)
		w := httptest.NewRecorder()
		handle.ServeHTTP(w, r)
		if w.Code != test.status || strings.Contains(w.Body.String(), "real-key") || strings.Contains(w.Body.String(), "untrusted") {
			t.Fatal(w.Code, w.Body.String())
		}
	}
	if calls != 1 {
		t.Fatal(calls)
	}
}

func TestChatToolRoundTrip(t *testing.T) {
	request, _, err := translateRequest([]byte(`{"model":"one","instructions":"rules","input":[
 {"type":"message","role":"developer","content":[{"type":"input_text","text":"dev"}]},
 {"type":"message","role":"user","content":[{"type":"input_text","text":"pic"},{"type":"input_image","image_url":"data:image/png;base64,AAAA"}]},
 {"type":"additional_tools","tools":[{"type":"custom","name":"apply_patch"}]},
 {"type":"function_call","namespace":"files","name":"read","arguments":"{}","call_id":"read"},
 {"type":"function_call_output","call_id":"read","output":[{"type":"input_text","text":"content"}]}],
 "tools":[{"type":"namespace","name":"files","tools":[{"type":"function","name":"read","parameters":{"type":"object"}}]}],
 "text":{"format":{"type":"json_schema","name":"review","schema":{"type":"object"}}},"reasoning":{"effort":"high"}
 }`), "one", "")
	body, tools := request.Chat, request.Tools
	if err != nil {
		t.Fatal(err)
	}
	messages := wireArray(body["messages"])
	if len(tools) != 2 || wireMap(messages[1])["role"] != "system" || wireMap(messages[4])["content"] != "content" || body["reasoning_effort"] != "high" || wireMap(body["response_format"])["json_schema"] == nil {
		t.Fatal(body)
	}
	var result wireObject
	if err := json.Unmarshal([]byte(`{"choices":[{"message":{"tool_calls":[
 {"id":"p","function":{"name":"apply_patch","arguments":"{\"input\":\"patch\"}"}},
 {"id":"r","function":{"name":"files__read","arguments":"{}"}}]}}],
 "usage":{"prompt_tokens":12,"completion_tokens":9,"prompt_tokens_details":{"cached_tokens":7}}}`), &result); err != nil {
		t.Fatal(err)
	}
	raw, err := translateResponse("one", result, tools, false)
	if err != nil {
		t.Fatal(err)
	}
	var response wireObject
	if err := json.Unmarshal([]byte(raw), &response); err != nil {
		t.Fatal(err)
	}
	items := wireArray(response["output"])
	if wireMap(items[0])["input"] != "patch" || wireMap(items[0])["type"] != "custom_tool_call" || wireMap(items[1])["namespace"] != "files" || wireMap(items[1])["name"] != "read" || wireMap(response["usage"])["total_tokens"] != float64(21) {
		t.Fatal(response)
	}
	if _, err := translateResponse("one", result, nil, false); err == nil {
		t.Error("accepted a tool outside the session")
	}
}

func TestChatGoalHistory(t *testing.T) {
	goal := wireObject{"type": "function_call_output", "namespace": "agent", "name": "goal_objective", "output": "Saved objective"}
	request := wireObject{"model": "one", "input": []any{goal, wireObject{"role": "user", "content": "Continue"}}}
	raw, _ := json.Marshal(request)
	translated, _, err := translateRequest(raw, "one", "")
	body := translated.Chat
	if err != nil {
		t.Fatal(err)
	}
	messages := wireArray(body["messages"])
	if len(messages) != 2 || wireMap(messages[0])["role"] != "user" || wireMap(messages[0])["content"] != "Saved objective" || wireMap(messages[1])["content"] != "Continue" {
		t.Fatal(messages)
	}
	goal["namespace"] = "other"
	raw, _ = json.Marshal(request)
	if _, _, err := translateRequest(raw, "one", ""); err == nil {
		t.Fatal("accepted an unrelated tool result without a call ID")
	}
}

// The real App Server calls the loopback bridge and receives a tool result.
// Only the paid provider SDK is replaced, at its stdin/stdout boundary.
func TestChatProviderCodexToolTurn(t *testing.T) {
	ctx, client := startFixtureChat(t, `
assert any(tool["function"]["name"] == "read_fixture" for tool in body["tools"])
if any("fixture-result" in str(m["content"]) for m in body["messages"] if m["role"] == "tool"):
    message = {"role":"assistant","content":"fixture-finished"}
elif body["messages"][-1]["role"] == "system" and "discarded before execution" in body["messages"][-1]["content"]:
    message = {"role":"assistant","tool_calls":[{"id":"call1","type":"function","function":{"name":"read_fixture","arguments":"{}"}}]}
else:
    message = {"role":"assistant","tool_calls":[{"id":"bad","type":"function","function":{"name":"read_fixture","arguments":"{"}}]}
`)
	var thread struct{ Thread struct{ ID string } }
	err := client.Call(ctx, "thread/start", wireObject{"environments": []string{}, "dynamicTools": []wireObject{{"name": "read_fixture", "description": "Read fixture", "inputSchema": wireObject{"type": "object", "properties": wireObject{}}}}}, &thread)
	if err != nil {
		t.Fatal(err)
	}
	calls, finished := 0, false
	err = client.Turn(ctx, thread.Thread.ID, wireObject{"input": []wireObject{{"type": "text", "text": "Use read_fixture."}}}, func(_ context.Context, m Message) error {
		if m.Method == "item/tool/call" {
			if strings.Contains(string(m.Params), `"bad"`) {
				t.Error("rejected tool reached Codex")
			}
			calls++
			return client.Reply(m.ID, wireObject{"success": true, "contentItems": []wireObject{{"type": "inputText", "text": "fixture-result"}}})
		}
		if m.Method == "item/completed" && strings.Contains(string(m.Params), "fixture-finished") {
			finished = true
		}
		return client.Reject(m)
	})
	if err != nil || calls != 1 || !finished {
		t.Fatalf("calls=%d finished=%v err=%v", calls, finished, err)
	}
}

func TestRedPillPreviewWithNativeCodex(t *testing.T) {
	codextest.Require(t)
	ctx, cancel := context.WithTimeout(t.Context(), 25*time.Second)
	defer cancel()
	dir := t.TempDir()
	t.Setenv("ZENTRALE_INFERENCE_DIR", dir)
	// Force the SDK to wait for the transient display before it may return
	// the verified result. An EOF-buffered implementation would deadlock.
	t.Setenv("PATH", dir+":"+os.Getenv("PATH"))
	err := os.WriteFile(filepath.Join(dir, "node"), []byte(`#!/usr/bin/env python3
import json, pathlib, sys, time
body = json.load(sys.stdin)["body"]
assert body["stream"] and any(t["function"]["name"] == "attachment_read" for t in body["tools"])
print(json.dumps({"preview":"provisional"}), flush=True)
ready = pathlib.Path(__file__).with_name("seen")
for i in range(200):
    if ready.exists(): break
    time.sleep(0.01)
assert ready.exists()
json.dump({"status":200,"result":{"choices":[{"message":{"content":"verified result"}}]}}, sys.stdout)
`), 0700)
	if err != nil {
		t.Fatal(err)
	}
	discarded := make(chan struct{}, 1)
	client, err := StartSession(ctx, Session{
		Directory: testChatHome(t), Provider: domain.Provider{Kind: "redpill", Credential: "fixture"},
		Model: domain.LanguageModel{ID: "deepseek/test"},
		BeginPreview: func() (func(string), func()) {
			return func(text string) {
				if text != "provisional" || os.WriteFile(filepath.Join(dir, "seen"), nil, 0600) != nil {
					t.Error("unexpected preview")
				}
			}, func() { discarded <- struct{}{} }
		},
	})
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	var thread struct{ Thread struct{ ID string } }
	tool := wireObject{"name": "attachment_read", "description": "Read attachment", "inputSchema": wireObject{"type": "object", "properties": wireObject{}}}
	if err := client.Call(ctx, "thread/start", wireObject{"environments": []string{}, "dynamicTools": []wireObject{tool}}, &thread); err != nil {
		t.Fatal(err)
	}
	verified := false
	err = client.Turn(ctx, thread.Thread.ID, wireObject{"input": []wireObject{{"type": "text", "text": "test"}}}, func(_ context.Context, m Message) error {
		if strings.Contains(string(m.Params), "provisional") {
			t.Error("preview reached Codex")
		}
		if m.Method == "item/completed" && strings.Contains(string(m.Params), "verified result") {
			verified = true
		}
		return client.Reject(m)
	})
	if err != nil || !verified || len(discarded) != 1 {
		t.Fatal(err, verified, len(discarded))
	}
}

func TestRedPillPreviewScopeAndVerificationFailure(t *testing.T) {
	for _, scope := range []string{"main", "review", "structured", "nonstream", "side", "temporary", "subagent", "internal", "other-provider"} {
		t.Run(scope, func(t *testing.T) {
			opened, closed := 0, 0
			session := Session{Provider: domain.Provider{Kind: "redpill"}, Model: domain.LanguageModel{ID: "main"},
				ReviewerModelID: "review", Side: scope == "side", Temporary: scope == "temporary",
				BeginPreview: func() (func(string), func()) {
					opened++
					return func(string) {}, func() { closed++ }
				}}
			if scope == "other-provider" {
				session.Provider.Kind = "nearai"
			}
			body := wireObject{"model": "main", "input": "test", "stream": scope != "nonstream",
				"tools": []wireObject{{"type": "function", "name": "attachment_restore"}}}
			switch scope {
			case "review":
				body["model"] = "review"
			case "internal":
				delete(body, "tools")
			case "structured":
				body["text"] = wireObject{"format": wireObject{"type": "json_object"}}
			}
			raw, _ := json.Marshal(body)
			r := httptest.NewRequest("POST", "/responses", strings.NewReader(string(raw)))
			r.Header.Set("Authorization", "Bearer token")
			if scope == "subagent" {
				r.Header.Set("X-OpenAI-Subagent", "review")
			}
			w := httptest.NewRecorder()
			handler := chatHandler(session, "token", func(context.Context, domain.Provider, wireObject) (wireObject, error) {
				return wireObject{"choices": []any{wireObject{"message": wireObject{"content": "unverified"}}}}, errors.New("bad receipt")
			})
			handler.ServeHTTP(w, r)
			want := 0
			if scope == "main" {
				want = 1
			}
			if opened != want || closed != want || w.Code != 502 || strings.Contains(w.Body.String(), "unverified") || strings.Contains(w.Body.String(), "data:") {
				t.Fatal(opened, closed, w.Code, w.Body.String())
			}
		})
	}
}

func startFixtureChat(t *testing.T, model string) (context.Context, *Client) {
	t.Helper()
	codextest.Require(t)
	// t.Context is cancelled before cleanup. Keep the socket alive until
	// client.Close has waited for the worker to flush its home directory.
	ctx, cancel := context.WithTimeout(context.Background(), 25*time.Second)
	t.Cleanup(cancel)
	dir := t.TempDir()
	t.Setenv("ZENTRALE_INFERENCE_DIR", dir)
	python, err := exec.LookPath("python3")
	if err != nil {
		t.Fatal(err)
	}
	if err = os.MkdirAll(filepath.Join(dir, "venv/bin"), 0700); err != nil {
		t.Fatal(err)
	}
	if err = os.Symlink(python, filepath.Join(dir, "venv/bin/python")); err != nil {
		t.Fatal(err)
	}
	err = os.WriteFile(filepath.Join(dir, "lebrel.py"), []byte(`
import json, os, sys
data = json.load(sys.stdin)
assert data["apiKey"] == "fixture-only-key" and data["kind"] == "lebrel"
assert "fixture-only-key" not in repr(os.environ) + repr(sys.argv) + repr(data["body"])
body = data["body"]
assert body["stream"] is False
`+model+`
print(json.dumps({"status":200,"result":{"choices":[{"message":message}],"usage":{"prompt_tokens":11,"completion_tokens":3}}}))
`), 0600)
	if err != nil {
		t.Fatal(err)
	}
	home := testChatHome(t)
	client, err := StartSession(ctx, Session{Directory: home, Provider: domain.Provider{Kind: "lebrel", Credential: "fixture-only-key", OwnerID: "user"}, Model: domain.LanguageModel{ID: "lebrel/deepseek-v4.1-flash-uncensored"}})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(client.Close)
	data, err := os.ReadFile(filepath.Join(home, "config.toml"))
	if err != nil || strings.Contains(string(data), "fixture-only-key") || strings.Contains(string(data), "api.lebrel.ai") {
		t.Fatal("invalid local configuration", err)
	}
	return ctx, client
}

func TestChatProviderNativeGoalContext(t *testing.T) {
	ctx, client := startFixtureChat(t, `
for m in body["messages"]:
    if m["role"]=="tool" and not m.get("tool_call_id"):
        print(json.dumps({"status":400}))
        sys.exit()
seen = any("fixture-objective" in str(m["content"]) for m in body["messages"])
message = {"role":"assistant","content":"goal-carried" if seen else "stage-one"}
`)
	var thread struct{ Thread struct{ ID string } }
	err := client.Call(ctx, "thread/start", wireObject{"environments": []string{}}, &thread)
	if err != nil {
		t.Fatal(err)
	}
	client.Steering = &TurnSteering{AfterStart: func(ctx context.Context) error {
		return client.Call(ctx, "thread/goal/set", wireObject{"threadId": thread.Thread.ID, "objective": "fixture-objective", "status": "active", "origin": "automatic"}, nil)
	}}
	finished := false
	handle := func(_ context.Context, m Message) error {
		if m.Method == "item/completed" && strings.Contains(string(m.Params), "goal-carried") {
			finished = true
		}
		return client.Reject(m)
	}
	if err := client.Turn(ctx, thread.Thread.ID, wireObject{"input": []wireObject{{"type": "text", "text": "Work on a fixture."}}}, handle); err != nil {
		t.Fatal(err)
	}
	followed, err := client.FollowGoalTurn(ctx, thread.Thread.ID, func() bool { return true }, func() {}, handle)
	if err != nil || !followed || !finished {
		t.Fatalf("followed=%v finished=%v err=%v", followed, finished, err)
	}
}

func TestChatToolArgumentEncodings(t *testing.T) {
	for _, args := range []any{`{"input":"a\\b"}`, `"{\"input\":\"a\\\\b\"}"`, wireObject{"input": `a\b`}} {
		request, _, err := translateRequest([]byte(`{"model":"one","input":"test","tools":[{"type":"function","name":"read"}]}`), "one", "")
		if err != nil {
			t.Fatal(err)
		}
		call := wireObject{"id": "id", "function": wireObject{"name": "read", "arguments": args}}
		raw, err := translateResponse("one", wireObject{"choices": []any{wireObject{"message": wireObject{"tool_calls": []any{call}}}}}, request.Tools, false)
		if err != nil {
			t.Fatal(err)
		}
		var reply struct{ Output []struct{ Arguments string } }
		var parsed wireObject
		if json.Unmarshal([]byte(raw), &reply) != nil || len(reply.Output) != 1 || json.Unmarshal([]byte(reply.Output[0].Arguments), &parsed) != nil || parsed["input"] != `a\b` {
			t.Fatalf("argument conversion lost data: %s", raw)
		}
	}
}

func TestChatToolCorrection(t *testing.T) {
	call := func(id, name string, args any) wireObject {
		return wireObject{"id": id, "type": "function", "function": wireObject{"name": name, "arguments": args}}
	}
	good := call("correct", "read", `{"file":"ok"}`)
	for _, test := range []struct {
		name      string
		bad       []any
		failAgain bool
	}{
		{"undeclared", []any{call("1", "private-name", "{}")}, false},
		{"missing id", []any{call("", "read", "{}")}, false},
		{"duplicate id", []any{good, good}, false},
		{"invalid JSON", []any{good, call("2", "read", "{private-arguments")}, false},
		{"null", []any{call("1", "read", "null")}, false},
		{"custom input", []any{call("1", "patch", "{}")}, false},
		{"still invalid", []any{call("1", "private-name", "private-arguments")}, true},
	} {
		t.Run(test.name, func(t *testing.T) {
			attempts, billed := 0, 0
			session := Session{Model: domain.LanguageModel{ID: "one"}, Provider: domain.Provider{Kind: "redpill"}}
			session.RejectedToolUsage = func(usage providers.Result) error {
				billed += usage.InputTokens + usage.OutputTokens
				return nil
			}
			handler := chatHandler(session, "token", func(_ context.Context, provider domain.Provider, body wireObject) (wireObject, error) {
				attempts++
				calls, text := test.bad, "private-content"
				if attempts > 1 {
					data, _ := json.Marshal(body)
					messages := wireArray(body["messages"])
					if attempts > 2 || provider.Kind != "redpill" || body["model"] != "one" || body["stream"] != false || len(wireArray(body["tools"])) != 2 ||
						strings.Contains(string(data), "private-") || wireMap(messages[len(messages)-1])["role"] != "system" {
						t.Fatal("unsafe or unbounded correction")
					}
					if !test.failAgain {
						calls, text = []any{good}, ""
					}
				}
				return wireObject{"choices": []any{wireObject{"message": wireObject{"content": text, "tool_calls": calls}}},
					"usage": wireObject{"prompt_tokens": float64(20), "completion_tokens": float64(5)}}, nil
			})
			r := httptest.NewRequest("POST", "/responses", strings.NewReader(`{"input":"test","model":"one","stream":true,"tools":[{"type":"function","name":"read"},{"type":"custom","name":"patch"}]}`))
			r.Header.Set("Authorization", "Bearer token")
			w := httptest.NewRecorder()
			handler.ServeHTTP(w, r)
			body := w.Body.String()
			if attempts != 2 || strings.Contains(body, "private-") {
				t.Fatal(attempts, body)
			}
			if test.failAgain {
				if w.Code != 502 || billed != 50 || strings.Contains(body, "data:") || !strings.Contains(body, "not in the supplied list") {
					t.Fatal(w.Code, billed, body)
				}
			} else if w.Code != 200 || billed != 25 || strings.Count(body, "response.output_item.done") != 1 || !strings.Contains(body, `"call_id":"correct"`) || !strings.Contains(body, `"total_tokens":25`) {
				t.Fatal(w.Code, billed, body)
			}
		})
	}
}

func wireMap(v any) wireObject { obj, _ := v.(wireObject); return obj }
