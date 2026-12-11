package codexproxy

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/codextest"
	"github.com/lklehnert/zentrale/providers"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

type githubReviewModel func(context.Context, providers.Request) (providers.Result, error)

func (model githubReviewModel) Complete(ctx context.Context, request providers.Request) (providers.Result, error) {
	return model(ctx, request)
}

func TestGitHubWriteUsesCodexApproval(t *testing.T) {
	codextest.Require(t)
	for _, outcome := range []string{"allow", "deny"} {
		t.Run(outcome, func(t *testing.T) {
			ctx, cancel := context.WithTimeout(t.Context(), 15*time.Second)
			defer cancel()
			var writes, reviews atomic.Int32
			server := mcp.NewServer(&mcp.Implementation{Name: "github-fixture", Version: "1"}, nil)
			server.AddTool(&mcp.Tool{
				Name:        "write_repository",
				InputSchema: json.RawMessage(`{"type":"object","properties":{"repository":{"type":"string"},"method":{"type":"string"},"path":{"type":"string"}}}`),
			}, func(context.Context, *mcp.CallToolRequest) (*mcp.CallToolResult, error) {
				if reviews.Load() == 0 {
					t.Error("GitHub write ran before Codex reviewed it")
				}
				writes.Add(1)
				return &mcp.CallToolResult{Content: []mcp.Content{&mcp.TextContent{Text: "updated fixture"}}}, nil
			})
			mcpHTTP := httptest.NewServer(mcp.NewStreamableHTTPHandler(
				func(*http.Request) *mcp.Server { return server },
				&mcp.StreamableHTTPOptions{Stateless: true, JSONResponse: true},
			))
			defer mcpHTTP.Close()

			baseURL := codextest.Responses(t, githubReviewModel(func(_ context.Context, request providers.Request) (providers.Result, error) {
				if strings.Contains(request.System, "user_authorization") {
					reviews.Add(1)
					return providers.Result{Text: `{"risk_level":"low","user_authorization":"high","outcome":"` + outcome + `","rationale":"Fixture decision."}`}, nil
				}
				if len(request.Messages) != 0 && request.Messages[len(request.Messages)-1].Role == "tool" {
					return providers.Result{Text: "Done."}, nil
				}
				return providers.Result{Calls: []providers.Call{{
					ID: "github-write", Name: "mcp__github__write_repository",
					Arguments: map[string]any{"repository": "fixture/repo", "method": "POST", "path": "issues"},
				}}}, nil
			}))
			client, err := StartSession(ctx, Session{
				Directory: t.TempDir(), CacheKey: "github-review", Model: domain.LanguageModel{ID: "test"},
				Provider: domain.Provider{Kind: "openai", BaseURL: baseURL},
				MCPURL:   mcpHTTP.URL, MCPKey: "fixture-mcp-key", MCPServers: []string{"github"},
			})
			if err != nil {
				t.Fatal(err)
			}
			defer client.Close()
			var thread struct{ Thread struct{ ID string } }
			if err := client.Call(ctx, "thread/start", map[string]any{"environments": []string{}}, &thread); err != nil {
				t.Fatal(err)
			}
			if err := client.Turn(ctx, thread.Thread.ID, map[string]any{
				"input": []map[string]string{{"type": "text", "text": "Create a synthetic fixture issue."}},
			}, func(_ context.Context, message Message) error { return client.Reject(message) }); err != nil {
				t.Fatal(err)
			}
			wantWrites := int32(0)
			if outcome == "allow" {
				wantWrites = 1
			}
			if reviews.Load() != 1 || writes.Load() != wantWrites {
				t.Fatalf("reviews=%d writes=%d, want one review and %d writes", reviews.Load(), writes.Load(), wantWrites)
			}
		})
	}
}
