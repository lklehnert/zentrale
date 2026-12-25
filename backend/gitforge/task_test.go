package gitforge

import (
	"context"
	"io"
	"net/http"
	"strings"
	"testing"
)

func TestFetchGitHubTaskSource(t *testing.T) {
	for _, tc := range []struct {
		name, link, path, body, description string
	}{
		{
			name: "issue", link: "https://GitHub.com/octocat/example/issues/42/?ref=share#issuecomment-99",
			path:        "/repos/octocat/example/issues/42",
			body:        `{"html_url":"https://github.com/octocat/example/issues/42","title":"Fix layout","body":"<script>external()</script>"}`,
			description: "<script>external()</script>",
		},
		{
			name: "pull request", link: "https://github.com/octocat/example/pull/42",
			path: "/repos/octocat/example/pulls/42",
			body: `{"html_url":"https://github.com/octocat/example/pull/42","title":"Fix layout","body":null}`,
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			client := &http.Client{Transport: concurrentTransport(func(request *http.Request) (*http.Response, error) {
				if request.Method != http.MethodGet || request.URL.String() != "https://api.github.com"+tc.path ||
					request.Header.Get("Authorization") != "" {
					t.Fatalf("unexpected upstream request: %s %s", request.Method, request.URL)
				}
				return &http.Response{StatusCode: http.StatusOK, Body: io.NopCloser(strings.NewReader(tc.body))}, nil
			})}
			source, err := fetchGitHubTaskSource(context.Background(), client, tc.link)
			wantURL := "https://github.com/octocat/example/" + strings.TrimPrefix(tc.path, "/repos/octocat/example/")
			wantURL = strings.Replace(wantURL, "/pulls/", "/pull/", 1)
			if err != nil || source.URL != wantURL || source.Title != "Fix layout" || source.Description != tc.description {
				t.Fatalf("source = %+v, error = %v", source, err)
			}
		})
	}
}

func TestFetchGitHubTaskSourceRejectsUnsafeLinksBeforeRequest(t *testing.T) {
	client := &http.Client{Transport: concurrentTransport(func(request *http.Request) (*http.Response, error) {
		t.Fatalf("unexpected upstream request: %s", request.URL)
		return nil, nil
	})}
	for _, link := range []string{
		"http://github.com/org/repo/issues/1",
		"https://github.com.attacker.test/org/repo/issues/1",
		"https://github.com@attacker.test/org/repo/issues/1",
		"https://attacker@github.com/org/repo/issues/1",
		"https://github.com:443/org/repo/issues/1",
		"https://github.com/org/../issues/1",
		"https://github.com/org/repo%2Fissues/1",
		"https://github.com/org/repo/issues/1/../../pull/2",
		"https://github.com/org/repo/discussions/1",
	} {
		if _, err := fetchGitHubTaskSource(context.Background(), client, link); err == nil {
			t.Errorf("accepted %s", link)
		}
	}
}

func TestFetchGitHubTaskSourceRejectsUnusableResponses(t *testing.T) {
	for _, tc := range []struct {
		name, body string
		status     int
	}{
		{"redirect", "", http.StatusFound},
		{"private or missing", "", http.StatusNotFound},
		{"rate limited", "", http.StatusTooManyRequests},
		{"malformed", "not JSON", http.StatusOK},
		{"wrong URL", `{"html_url":"https://other.example/","title":"External title"}`, http.StatusOK},
		{"pull request from issue endpoint", `{"html_url":"https://github.com/org/repo/issues/1","title":"External title","pull_request":{}}`, http.StatusOK},
		{"oversized", strings.Repeat(" ", 1<<20+1), http.StatusOK},
	} {
		t.Run(tc.name, func(t *testing.T) {
			calls := 0
			client := *githubTaskClient
			client.Transport = concurrentTransport(func(request *http.Request) (*http.Response, error) {
				calls++
				return &http.Response{
					StatusCode: tc.status,
					Header:     http.Header{"Location": {"https://other.example/"}},
					Body:       io.NopCloser(strings.NewReader(tc.body)),
				}, nil
			})
			if _, err := fetchGitHubTaskSource(context.Background(), &client, "https://github.com/org/repo/issues/1"); err == nil {
				t.Fatal("accepted unusable GitHub response")
			}
			if calls != 1 {
				t.Fatalf("made %d requests, want 1", calls)
			}
		})
	}
}
