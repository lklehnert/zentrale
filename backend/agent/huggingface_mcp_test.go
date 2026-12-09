package agent

import (
	"context"
	"fmt"
	"io"
	"net/http"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestCodexResumesChatWithNewDatasetTools(t *testing.T) {
	engine, _ := testEngine(t, nil)
	owner := addTestChatUser(t, engine, "hf-owner")
	chat := createTestShortChat(t, engine, owner)
	const content = "name,value\nsynthetic,7\n"
	const bearer = "hf_OnlyAFixtureCredential"
	hub := engine.HubFor(owner)
	received := make(chan struct{}, 1)
	hub.Client.Transport = webTransportFunc(func(req *http.Request) (*http.Response, error) {
		if req.URL.Host != "huggingface.co" || req.Header.Get("Authorization") != "Bearer "+bearer {
			return nil, fmt.Errorf("incorrect Hugging Face request")
		}
		var body string
		switch req.URL.Path {
		case "/api/whoami-v2":
			body = `{"type":"user","name":"fixture-owner"}`
		case "/datasets/fixture-owner/data/resolve/main/example.csv":
			body = content
			received <- struct{}{}
		default:
			return nil, fmt.Errorf("unexpected Hub path")
		}
		return &http.Response{StatusCode: http.StatusOK, Header: make(http.Header),
			ContentLength: int64(len(body)), Body: io.NopCloser(strings.NewReader(body)), Request: req}, nil
	})
	useCodexTestProvider(t, engine, providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		last := request.Messages[len(request.Messages)-1]
		if last.Content == "Start before connecting Hugging Face." {
			return providers.Result{Text: "Ready."}, nil
		}
		if last.Role == "tool" {
			if !strings.Contains(last.Content, "example.csv") || strings.Contains(last.Content, bearer) {
				t.Errorf("unexpected download result: %s", last.Content)
			}
			return providers.Result{Text: "Downloaded."}, nil
		}
		tool := "mcp__huggingface__" + domain.HuggingFaceDownloadTool
		if !slices.ContainsFunc(request.Tools, func(spec providers.Tool) bool { return spec.Name == tool }) {
			t.Errorf("the resumed thread did not receive the dataset tool: %v", request.Tools)
			return providers.Result{Text: "No dataset tool."}, nil
		}
		return responseCalls(providers.Call{ID: "download-fixture", Name: tool, Arguments: map[string]any{
			"dataset": "fixture-owner/data", "file": "example.csv", "destination": "example.csv",
		}}), nil
	}))
	if err := engine.Prompt(chat.ID, "Start before connecting Hugging Face."); err != nil {
		t.Fatal(err)
	}
	if record := waitForAgent(t, engine, chat.ID); record.Status != "idle" {
		t.Fatal(record.Error)
	}
	before, err := engine.Store.CodexThread(chat.ID)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := hub.Connect(t.Context(), bearer); err != nil {
		t.Fatal(err)
	}
	if err := engine.Prompt(chat.ID, "Download the fixture CSV with the connected account."); err != nil {
		t.Fatal(err)
	}
	for deadline := time.Now().Add(5 * time.Second); ; {
		questions, err := engine.listAll("question", &chat.ID)
		if err != nil {
			t.Fatal(err)
		}
		if len(questions) == 1 {
			if questions[0]["approverUserId"] != owner || questions[0]["status"] != "open" {
				t.Fatalf("dataset approval is missing the conversation owner: %v", questions)
			}
			select {
			case <-received:
				t.Fatal("sent a Hugging Face request before owner approval")
			default:
			}
			if err := engine.AnswerQuestion(questions[0]["id"].(string), "Approve", "answered", ""); err != nil {
				t.Fatal(err)
			}
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("dataset approval did not appear")
		}
		time.Sleep(25 * time.Millisecond)
	}
	if record := waitForAgent(t, engine, chat.ID); record.Status != "idle" {
		t.Fatal(record.Error)
	}
	after, err := engine.Store.CodexThread(chat.ID)
	if err != nil || before.ThreadID != after.ThreadID {
		t.Fatal("connecting a Hub account changed the native thread", err)
	}
	for _, message := range readBranchMessages(t, engine, chat.ID) {
		if message.ToolName == domain.HuggingFaceDownloadTool && len(message.Attachments) == 1 {
			_, data, err := engine.Store.Attachment(chat.ID, message.Attachments[0].ID)
			if err != nil || string(data) != content {
				t.Fatal("wrong delivered attachment", err)
			}
			return
		}
	}
	t.Fatal("downloaded file not visible in the conversation")
}
