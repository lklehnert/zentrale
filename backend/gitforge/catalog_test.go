package gitforge

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"net/http"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

func TestRepositoryIdentityIsExact(t *testing.T) {
	client := NewClient()
	const prefix = "https://api.github.com/repos/team/demo"
	client.HTTP = &http.Client{Transport: concurrentTransport(func(r *http.Request) (*http.Response, error) {
		if r.URL.String() != prefix {
			t.Fatalf("unexpected route %s", r.URL)
		}
		const response = `{"id":9007199254740993,"name":"demo","full_name":"team/demo","ssh_url":"git@github.com:team/demo.git","permissions":{"admin":true}}`
		return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(response))}, nil
	})}
	repo, err := client.repository(context.Background(), account{Public: domain.GitConnection{Kind: "github"}}, "team/demo")
	if err != nil || repo.Identity != "9007199254740993" {
		t.Fatalf("provider identity changed to %q, %v", repo.Identity, err)
	}
}

func TestBrowseDoesNotRequireOrConferDeployKeyRights(t *testing.T) {
	for _, kind := range []string{"github", "gitlab"} {
		t.Run(kind, func(t *testing.T) {
			f := newForgeFixture(t, kind)
			f.connect(t)
			var requests int
			row := f.repository()
			row["permissions"] = map[string]any{"pull": true, "project_access": map[string]int{"access_level": 30}}
			f.service.Client.HTTP = &http.Client{Transport: concurrentTransport(func(r *http.Request) (*http.Response, error) {
				if r.Method != "GET" || strings.Contains(r.URL.Path, "keys") {
					t.Fatalf("unexpected request %s %s", r.Method, r.URL)
				}
				var response any = row
				if r.URL.Query().Has("page") {
					if r.URL.Query().Has("min_access_level") || (kind == "github" && !strings.Contains(r.URL.Query().Get("affiliation"), "collaborator")) {
						t.Fatalf("list excludes collaborators: %s", r.URL)
					}
					response = []any{row}
					requests++
				}
				data, _ := json.Marshal(response)
				return &http.Response{StatusCode: 200, Body: io.NopCloser(bytes.NewReader(data))}, nil
			})}
			ctx := context.Background()
			browse, err := f.service.Repositories(ctx, kind, "DeMo", 0, false)
			if err != nil || len(browse.Items) != 1 || browse.Items[0].CanManageDeployKeys {
				t.Fatal(browse, err)
			}
			managed, err := f.service.Repositories(ctx, kind, "", 0, true)
			if err != nil || len(managed.Items) != 0 || requests != 1 {
				t.Fatal(managed, requests, err)
			}
			if _, err = f.service.SaveProject(ctx, domain.Project{ID: "project", GitConnectionID: kind, RepositoryID: browse.Items[0].ID}); err == nil || !strings.Contains(err.Error(), "permission to manage deploy keys") {
				t.Fatalf("must recheck the selected repository: %v", err)
			}
		})
	}
}
