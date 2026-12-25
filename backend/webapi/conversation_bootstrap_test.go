package webapi

import (
	"encoding/json"
	"fmt"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

// Include many unrelated agents, model wire blobs and old job output: a tiny
// response alone is not evidence that server-side loading is bounded.
func seedBootstrapHistory(t testing.TB, f *apiFixture, agents, messages, jobs int) {
	t.Helper()
	saveBootstrapResource(t, f, "project", "history-project", "", map[string]any{"name": "History"})
	wire := strings.Repeat("private-provider-wire", 2048)
	writes := []datastore.ResourceWrite{}
	flush := func() {
		if err := f.engine.Store.SaveResources(writes); err != nil {
			t.Fatal(err)
		}
		writes = nil
	}
	add := func(kind, id, parent string, value map[string]any) {
		value["id"] = id
		writes = append(writes, datastore.ResourceWrite{Kind: kind, ID: id, Parent: parent, Value: value})
		if len(writes) == 100 {
			flush()
		}
	}
	for n := range agents {
		id, role := fmt.Sprintf("history-agent-%04d", n), "child"
		if n == 0 {
			role = "main"
		}
		add("agent", id, "history-project", map[string]any{"projectId": "history-project", "role": role, "summary": wire, "reasoningLevel": "xhigh"})
	}
	for n := range messages {
		parent := "history-agent-0000"
		if n%2 != 0 {
			parent = fmt.Sprintf("history-agent-%04d", 1+n%(agents-1))
		}
		id := fmt.Sprintf("history-message-%05d", n)
		add("message", id, parent, map[string]any{
			"agentId": parent, "role": "assistant", "content": "visible transcript", "wire": wire,
			"attachments": []map[string]any{{"id": "attachment-" + id, "name": "trace.txt", "mimeType": "text/plain", "size": 42, "path": "uploads/trace.txt", "machineId": "worker"}}})
		add("tool_activity", id, parent, map[string]any{"agentId": parent, "activities": []map[string]any{
			{"name": "exec", "arguments": `{"cmd":"build"}`, "content": "build output", "network": false, "justification": "test build"}}})
		add("file_change", id, parent, map[string]any{
			"agentId": parent, "messageId": id, "path": "example.go", "kind": "modified", "patch": "-old\n+new\n", "added": 1, "removed": 1})
	}
	for n := range jobs {
		status := "completed"
		if n < 3 {
			status = "running"
		}
		add("job", fmt.Sprintf("history-job-%05d", n), "history-agent-0000", map[string]any{
			"agentId": "history-agent-0000", "command": "build", "status": status, "output": wire})
	}
	flush()
}

// Mirror the complete production selection in frontend/src/conversation-bootstrap.ts
// (including agent-transcript.ts messageFields). In particular wire and full
// tool/diff data remain required by the UI; a wire-free query is not a faithful
// benchmark of the reported initial-conversation request.
const historyBootstrapQuery = `query{conversation(legacy:"history-project",id:""){
 workspace { id name directory managedWorkspace machineIds poolIds commitName commitEmail gitConnectionId repositoryId repositoryName }
 related { id name role status parentId approverId projectId providerId modelId machineId error contextStart }
 agent { id name role status parentId approverId projectId providerId modelId machineId error contextStart reasoningLevel contextWindow contextTokens }
 messages { id agentId role content wire callId toolName createdAt
   attachments { id name mimeType size path machineId }
   activities { name arguments content network justification }
   change { id path kind patch added removed truncated notice }
   changes { id path kind patch added removed truncated notice } }
 goal { id agentId objective origin status requestedStatus requestReason sourceInputIds revision continuations blockedAttempts blocker reason evidence createdAt updatedAt }
 agentInputs { id agentId projectId text mode status createdAt deliveredAt attachments { id name mimeType size path machineId } }
 agentRunState { agentId phase error hostKey { host fingerprint publicKey } }
 questions { id title options mode status answer agentId }
 jobs { id command status error startedAt machineId agentId timeoutMs }
 modelDefaults { main { providerId modelId reasoningLevel } approver { providerId modelId reasoningLevel } }
 }}`

func TestConversationBootstrapLargeHistoryDefaultAgent(t *testing.T) {
	f := bootstrapFixture(t)
	seedBootstrapHistory(t, f, 64, 256, 256)
	data := requireData(t, f.query(t, historyBootstrapQuery, nil))["conversation"].(map[string]any)
	if data["agent"].(map[string]any)["id"] != "history-agent-0000" || len(data["related"].([]any)) != 64 ||
		len(data["messages"].([]any)) != 100 || len(data["jobs"].([]any)) != 3 {
		t.Fatal("history was not scoped/bounded to the default main agent")
	}
	if data["agent"].(map[string]any)["reasoningLevel"] != "xhigh" {
		t.Fatal("the selected agent's reasoning level was not projected")
	}
	for _, entry := range data["messages"].([]any) {
		message := entry.(map[string]any)
		activity := message["activities"].([]any)[0].(map[string]any)
		changes := message["changes"].([]any)
		if message["wire"] != strings.Repeat("private-provider-wire", 2048) ||
			activity["arguments"] != `{"cmd":"build"}` || activity["content"] != "build output" ||
			message["change"].(map[string]any)["patch"] != "-old\n+new\n" || len(changes) != 1 ||
			changes[0].(map[string]any)["patch"] != "-old\n+new\n" || len(message["attachments"].([]any)) != 1 {
			t.Fatal("production wire/activity/patch/attachment selection lost data")
		}
	}
}

func BenchmarkConversationBootstrapLargeHistory(b *testing.B) {
	f := bootstrapFixture(b)
	seedBootstrapHistory(b, f, 300, 3000, 1000)
	// Excludes DB creation, authentication and seeding; includes HTTP, session
	// validation, resolver/SQL work, JSON encoding and client decoding.
	b.ReportAllocs()
	b.ResetTimer()
	before := f.engine.Store.ReadQueryCount()
	for n := 0; n < b.N; n++ {
		data := requireData(b, f.query(b, historyBootstrapQuery, nil))["conversation"].(map[string]any)
		if len(data["messages"].([]any)) != 100 || len(data["jobs"].([]any)) != 3 {
			b.Fatal("unexpected bounded history")
		}
	}
	b.ReportMetric(float64(f.engine.Store.ReadQueryCount()-before)/float64(b.N), "readSQL/op")
}

func TestConversationSidebarPagesAfterAccessAndKeepsDirectory(t *testing.T) {
	f := bootstrapFixture(t)
	seedBootstrapHistory(t, f, 3, 0, 0)
	var writes []datastore.ResourceWrite
	for n := range 212 {
		id := fmt.Sprintf("chat-%03d", n)
		owner := domain.InitialUserID
		if n >= 210 {
			owner = "someone-else"
		}
		writes = append(writes, datastore.ResourceWrite{Kind: "agent", ID: id, Value: domain.Agent{
			ID: id, ChatOwnerID: owner, Role: "main", ChatPinned: n%2 == 0,
			ChatUpdatedAt: time.Date(2030, 1, 1, 1, n, 0, 0, time.UTC).Format(time.RFC3339),
		}})
	}
	if err := f.engine.Store.SaveResources(writes); err != nil {
		t.Fatal(err)
	}
	data := requireData(t, f.query(t, `query{
		sidebar:conversationDirectory(sidebar:true){id chatPinned}
		all:conversationDirectory{id}
	}`, nil))
	sidebar := data["sidebar"].([]any)
	if len(sidebar) != 200 || len(data["all"].([]any)) != 213 {
		t.Fatal("filtering lost history or included foreign chats")
	}
	for i, row := range sidebar {
		want := fmt.Sprintf("chat-%03d", 208+i/100-2*(i%100))
		entry := row.(map[string]any)
		if entry["id"] != want || entry["chatPinned"] != (i < 100) {
			t.Fatalf("row %d: wanted %s, got %v", i, want, entry)
		}
	}
}

func TestSidebarFollowsRecentWorkAcrossTypes(t *testing.T) {
	f := bootstrapFixture(t)
	seedBootstrapHistory(t, f, 3, 0, 0)
	for _, id := range []string{"older", "newer"} {
		saveBootstrapResource(t, f, "agent", id, "", map[string]any{"role": "main", "chatOwnerId": domain.InitialUserID})
	}
	top := func(want string) {
		t.Helper()
		rows := requireData(t, f.query(t, `{conversationDirectory(sidebar:true){id}}`, nil))["conversationDirectory"].([]any)
		if got := rows[0].(map[string]any)["id"]; got != want {
			t.Fatalf("expected %q first, got %v", want, rows)
		}
	}
	top("newer")
	saveBootstrapResource(t, f, "agent_input", "waiting", "older", map[string]any{"text": "Pending"})
	top("older")
	saveBootstrapResource(t, f, "message", "recent", "history-agent-0000", map[string]any{"role": "assistant"})
	top("history-agent-0000")
}

func BenchmarkConversationGPUI(b *testing.B) {
	f := bootstrapFixture(b)
	seedBootstrapHistory(b, f, 300, 3000, 1000)
	f.engine.Close()
	for _, item := range []struct{ field, query string }{
		{"conversationDirectory", `query { conversationDirectory(sidebar:true) { id name projectId role status chatPinned } }`},
		{"recentMessages", `query { recentMessages(agentId:"history-agent-0000") {
			id role content toolName toolCommand attachments{id name} activities{name arguments content justification}
			change{path patch notice} changes{path patch notice}
		} }`},
	} {
		b.Run(item.field, func(b *testing.B) {
			b.ReportAllocs()
			before := f.engine.Store.ReadQueryCount()
			for range b.N {
				rows := requireData(b, f.query(b, item.query, nil))[item.field].([]any)
				if len(rows) == 0 || item.field == "recentMessages" && len(rows) != 100 {
					b.Fatal("unexpected page size", len(rows))
				}
			}
			b.ReportMetric(float64(f.engine.Store.ReadQueryCount()-before)/float64(b.N), "readSQL/op")
		})
	}
}

func BenchmarkConversationSmallListsLargeHistory(b *testing.B) {
	f := bootstrapFixture(b)
	seedBootstrapHistory(b, f, 300, 3000, 1000)
	for _, item := range []struct{ name, query string }{
		{"projects", `query { projects(limit:500) { id name } }`},
		{"conversations", `query { conversations(workspaceId:"history-project",limit:500) { id projectId parentId approverId name role status } }`},
	} {
		b.Run(item.name, func(b *testing.B) {
			b.ReportAllocs()
			b.ResetTimer()
			before := f.engine.Store.ReadQueryCount()
			for range b.N {
				data := requireData(b, f.query(b, item.query, nil))
				if len(data[item.name].([]any)) == 0 {
					b.Fatal("empty collection")
				}
			}
			b.ReportMetric(float64(f.engine.Store.ReadQueryCount()-before)/float64(b.N), "readSQL/op")
		})
	}
}

func TestConversationQueriesDoNotGrowSQLCountWithHistory(t *testing.T) {
	queries := []string{
		`query { projects(limit:500) { id name } }`,
		`query { conversations(workspaceId:"history-project",limit:500) { id projectId parentId approverId name role status } }`,
		historyBootstrapQuery,
	}
	counts := make([]uint64, len(queries))
	for phase, size := range []int{10, 300} {
		// The generator assigns different parents at each size. Keep each
		// history independent and exclude the VM supervisor's periodic reads.
		f := bootstrapFixture(t)
		f.engine.Close()
		seedBootstrapHistory(t, f, size, size*10, size*3)
		for n, query := range queries {
			before := f.engine.Store.ReadQueryCount()
			requireData(t, f.query(t, query, nil))
			count := f.engine.Store.ReadQueryCount() - before
			t.Logf("agents=%d query=%d read statements=%d", size, n, count)
			if (n == 0 && count != 2) || (n == 1 && count != 3) {
				t.Fatalf("collection must use one batch query plus authentication and project ACL, got %d", count)
			}
			if phase == 0 {
				counts[n] = count
			} else if count != counts[n] {
				t.Fatalf("query %d SQL count grew with history: %d -> %d", n, counts[n], count)
			}
			if count > 18 {
				t.Fatalf("unbounded bootstrap reads: %d", count)
			}
		}
	}
}

func TestConversationBootstrapIncludesSavedSandboxObservation(t *testing.T) {
	f := bootstrapFixture(t)
	saveBootstrapResource(t, f, "project", "sandbox-project", "", map[string]any{"name": "Sandbox"})
	saveBootstrapResource(t, f, "machine", "sandbox-machine", "", map[string]any{"name": "Worker", "host": "unused.invalid", "sandbox": "auto"})
	saveBootstrapResource(t, f, "agent", "sandbox-agent", "sandbox-project", map[string]any{"projectId": "sandbox-project", "role": "main", "machineId": "sandbox-machine"})
	machine, err := f.engine.Remote.Connector.Machine("sandbox-machine")
	if err != nil {
		t.Fatal(err)
	}
	saveBootstrapResource(t, f, "sandboxStatus", machine.ID, "", map[string]any{
		"machineId": machine.ID, "mode": "auto", "level": "bwrap", "checkedAt": "2026-01-01T00:00:00Z",
		"configuration": agent.JSON(remote.WithMachineDefaults(machine)), "implementation": remote.SandboxImplementationID(),
	})
	response := f.query(t, `query{conversation(legacy:"sandbox-project"){sandboxMode sandboxStatus{machineId mode level checkedAt error}}}`, nil)
	data := requireData(t, response)["conversation"].(map[string]any)
	status, ok := data["sandboxStatus"].(map[string]any)
	if !ok || status["machineId"] != machine.ID || status["level"] != "bwrap" || status["mode"] != "auto" {
		t.Fatalf("saved observation lost during bootstrap: %v", response)
	}
}

func TestContextWindowReportsTheSelectedModelLimitAndConversationTokens(t *testing.T) {
	f := bootstrapFixture(t)
	saveBootstrapResource(t, f, "project", "context-project", "", map[string]any{"name": "Context"})
	saveBootstrapResource(t, f, "provider", "context-provider", "", map[string]any{"kind": "openai"})
	if err := f.engine.Store.PublishModels("context-provider",
		domain.LanguageModel{ID: "context-model", ContextWindow: 128000}); err != nil {
		t.Fatal(err)
	}
	saveBootstrapResource(t, f, "agent", "context-agent", "context-project", map[string]any{
		"projectId": "context-project", "role": "main", "providerId": "context-provider", "modelId": "context-model", "contextTokens": 32000,
	})

	response := f.query(t, `query {
		agent(id:"context-agent") { providerId modelId contextWindow contextTokens }
		conversation(legacy:"context-project") { agent { contextWindow contextTokens } }
	}`, nil)
	data := requireData(t, response)
	selected := data["conversation"].(map[string]any)["agent"].(map[string]any)
	for _, record := range []map[string]any{data["agent"].(map[string]any), selected} {
		if record["contextWindow"] != float64(128000) || record["contextTokens"] != float64(32000) {
			t.Fatalf("missing context metrics: %+v", response)
		}
	}
}

func TestConversationBootstrapDoesNotTransferStoredDetailMegabytes(t *testing.T) {
	f := bootstrapFixture(t)
	saveBootstrapResource(t, f, "project", "payload-project", "", map[string]any{"name": "Payload regression"})
	saveBootstrapResource(t, f, "agent", "payload-agent", "payload-project", map[string]any{
		"projectId": "payload-project", "role": "main", "summary": strings.Repeat("summary", 16384),
	})
	for index := 0; index < 32; index++ {
		saveBootstrapResource(t, f, "job", fmt.Sprintf("payload-job-%02d", index), "payload-agent", map[string]any{
			"agentId": "payload-agent", "status": "completed", "command": "build", "output": strings.Repeat("output", 10923),
		})
	}
	saveBootstrapResource(t, f, "message", "payload-message", "payload-agent", map[string]any{"agentId": "payload-agent", "role": "assistant", "content": "A short visible reply"})
	started := time.Now()
	compact := f.query(t, `query{conversation(legacy:"payload-project"){workspace{id name} related{id name} agent{id name} messages{id role content} jobs{id command status} questions{id title status} agentInputs{id text status}}}`, nil)
	requireData(t, compact)
	compactDuration := time.Since(started)
	legacy := f.query(t, `query{agent(id:"payload-agent"){id summary} messages:recentMessages(agentId:"payload-agent"){id content wire} jobs(agentId:"payload-agent",limit:500){id command status output}}`, nil)
	requireData(t, legacy)
	compactJSON, err := json.Marshal(compact)
	if err != nil {
		t.Fatal(err)
	}
	legacyJSON, err := json.Marshal(legacy)
	if err != nil {
		t.Fatal(err)
	}
	if len(legacyJSON) < 1024*1024 {
		t.Fatal("fixture no longer represents megabyte-sized legacy detail queries")
	}
	if len(compactJSON) > 16*1024 || len(compactJSON)*100 > len(legacyJSON) {
		t.Fatalf("bootstrap transferred detail blobs: compact=%d legacy=%d", len(compactJSON), len(legacyJSON))
	}
	t.Logf("fixture response bytes: bootstrap=%d legacy=%d; bootstrap HTTP+resolver duration=%s (not a production latency benchmark)", len(compactJSON), len(legacyJSON), compactDuration)
}

const bootstrapTestQuery = `query($projectId:String!, $agentId:String) {
 conversation(legacy:$projectId,id:$agentId) {
  workspace{id name} related{id role summary} agent{id role projectId parentId summary}
  messages{id role content attachments{id name path} activities{name} changes{id path}}
  questions{id status title mode} agentInputs{id status}
 }
}`

func bootstrapFixture(t testing.TB) *apiFixture {
	t.Helper()
	f := newAPIFixture(t)
	requireData(t, f.query(t, `mutation{setup(password:"correct test password",commitIdentity:{name:"Test",email:"test@example.test"})}`, nil))
	return f
}

func TestConversationBootstrapShowsDeletionProgressToProjectMembers(t *testing.T) {
	f := bootstrapFixture(t)
	f.engine.Close() // Keep the committed deletion in place for both reads.
	for _, project := range []struct{ id, owner string }{
		{"mine", "initial-admin"}, {"private", "another-owner"},
	} {
		saveBootstrapResource(t, f, "project", project.id, "", map[string]any{"name": project.id, "ownerId": project.owner})
		if err := f.engine.Store.BeginProjectDeletion(project.id); err != nil {
			t.Fatal(err)
		}
	}
	const query = `query($id:String!){conversation(legacy:$id,id:"retired-agent"){
		workspace{id operation{kind phase active}}
		related{id} messages{id}
	}}`
	data := requireData(t, f.query(t, query, map[string]any{"id": "mine"}))["conversation"].(map[string]any)
	project := data["workspace"].(map[string]any)
	if !reflect.DeepEqual(project["operation"], map[string]any{"kind": "delete", "phase": "cleanup", "active": true}) {
		t.Fatal("missing deletion progress", project)
	}
	if response := f.query(t, query, map[string]any{"id": "private"}); response["errors"] == nil {
		t.Fatal("deletion progress leaked to a non-member", response)
	}
}

func saveBootstrapResource(t testing.TB, f *apiFixture, kind, id, parent string, value map[string]any) {
	t.Helper()
	value["id"] = id
	if err := f.engine.Store.Save(kind, id, parent, value); err != nil {
		t.Fatal(err)
	}
}

func TestConversationAddressAndAccess(t *testing.T) {
	f := bootstrapFixture(t)
	group := func(member bool) {
		data := map[string]any{"ownerId": "another", "name": "Earlier team"}
		saveBootstrapResource(t, f, "project", "team", "", data)
		role := ""
		if member {
			role = "reader"
		}
		if err := f.engine.Store.ShareConversation("legacy", "another", domain.InitialUserID, role, false); err != nil {
			t.Fatal(err)
		}
	}
	saveBootstrapResource(t, f, "agent", "legacy", "team", map[string]any{"projectId": "team", "role": "main", "name": "Earlier"})
	group(true)
	saveBootstrapResource(t, f, "agent", "personal", "", map[string]any{"role": "main", "chatOwnerId": domain.InitialUserID, "chatPinned": true, "requireVpn": true})
	saveBootstrapResource(t, f, "agent", "wrong", "", map[string]any{"role": "main", "chatOwnerId": "another"})
	saveBootstrapResource(t, f, "agent", "conflict", "team", map[string]any{"role": "main", "projectId": "team", "chatOwnerId": domain.InitialUserID})
	saveBootstrapResource(t, f, "agent", "misplaced", "team", map[string]any{"role": "main", "projectId": "other"})
	saveBootstrapResource(t, f, "project", "other", "", map[string]any{"name": "also readable"})
	saveBootstrapResource(t, f, "agent", "incorrect", "team", map[string]any{"role": "main", "chatOwnerId": domain.InitialUserID})
	for _, id := range []string{"personal", "legacy", "wrong", "conflict", "misplaced"} {
		saveBootstrapResource(t, f, "message", "msg-"+id, id, map[string]any{"agentId": id, "role": "assistant", "content": "bound-to-" + id})
	}
	query := func(id, legacy string) map[string]any {
		return f.query(t, `query($id:String!,$legacy:String){
          conversation(id:$id,legacy:$legacy){
            agent{id role name chatPinned requireVpn}
            permission archived workspaceName
            messages{id content}
            questions{id}
            goal{id}
          }
        }`, map[string]any{"id": id, "legacy": legacy})
	}
	for _, item := range [][2]string{{"legacy", ""}, {"", "team"}, {"legacy", "team"}, {"personal", ""}} {
		id, legacy := item[0], item[1]
		data := requireData(t, query(id, legacy))["conversation"].(map[string]any)
		if id == "" {
			id = "legacy"
		}
		agent := data["agent"].(map[string]any)
		rows := data["messages"].([]any)
		if agent["id"] != id || len(rows) != 1 || rows[0].(map[string]any)["content"] != "bound-to-"+id {
			t.Fatal("wrong history", data)
		}
		if id == "personal" {
			if data["permission"] != "owner" || data["goal"] != nil || agent["requireVpn"] != true || agent["chatPinned"] != true {
				t.Fatal("lost personal controls", data)
			}
		} else if data["permission"] != "reader" {
			t.Fatal("lost membership", data)
		}
	}
	deny := func(id, legacy string) {
		if result := query(id, legacy); result["errors"] == nil || strings.Contains(fmt.Sprint(result), "bound-to-") {
			t.Fatal("unauthorized conversation", id, legacy, result)
		}
	}
	for _, item := range [][2]string{{"", ""}, {"wrong", ""}, {"conflict", ""}, {"misplaced", ""}, {"incorrect", ""}, {"personal", "team"}, {"legacy", "other"}, {"", "other"}} {
		deny(item[0], item[1])
	}
	for _, id := range []string{"wrong", "misplaced", "incorrect", "conflict"} {
		response := f.query(t, `query($id:String!){recentMessages(agentId:$id){content}}`, map[string]any{"id": id})
		if response["errors"] == nil || strings.Contains(fmt.Sprint(response), "bound-to-") {
			t.Fatal("unverified top-level conversation", id, response)
		}
	}
	group(false)
	deny("legacy", "")
	deny("", "team")
}

func TestConversationWithoutListingSiblings(t *testing.T) {
	f := bootstrapFixture(t)
	writes := []datastore.ResourceWrite{}
	saveBootstrapResource(t, f, "project", "old", "", map[string]any{"name": "Old"})
	for n := range 507 {
		id, role := fmt.Sprintf("a%04d", n), "child"
		if n == 506 {
			role = "main"
		}
		writes = append(writes, datastore.ResourceWrite{Kind: "agent", ID: id, Parent: "old", Value: domain.Agent{ID: id, Role: role, ProjectID: "old"}})
	}
	if err := f.engine.Store.SaveResources(writes); err != nil {
		t.Fatal(err)
	}
	f.engine.Close() // The supervisor also increments the store-wide read counter.
	before := f.engine.Store.ReadQueryCount()
	data := requireData(t, f.query(t, `{conversation(id:"",legacy:"old"){agent{id} permission}}`, nil))["conversation"].(map[string]any)
	if n := f.engine.Store.ReadQueryCount() - before; n > 2 || data["agent"].(map[string]any)["id"] != "a0506" {
		t.Fatalf("legacy link failed or read extra rows, %d queries %v", n, data)
	}
	snapshot := requireData(t, f.query(t, bootstrapTestQuery, map[string]any{"projectId": "old"}))["conversation"].(map[string]any)
	if snapshot["agent"].(map[string]any)["id"] != "a0506" || len(snapshot["related"].([]any)) != 500 {
		t.Fatal("selected agent depended on a truncated list")
	}
}

func TestConversationBootstrapAuthenticationAndProjectScope(t *testing.T) {
	f := newAPIFixture(t)
	vars := map[string]any{"projectId": "project-a"}
	if response := f.query(t, bootstrapTestQuery, vars); response["errors"] == nil || !strings.Contains(fmt.Sprint(response["errors"]), "authentication required") {
		t.Fatalf("unauthenticated bootstrap allowed: %v", response)
	}
	requireData(t, f.query(t, `mutation{setup(password:"correct test password",commitIdentity:{name:"Test",email:"test@example.test"})}`, nil))
	if response := f.query(t, bootstrapTestQuery, vars); response["errors"] == nil {
		t.Fatalf("unknown project accepted: %v", response)
	}
	saveBootstrapResource(t, f, "project", "project-a", "", map[string]any{"name": "A"})
	saveBootstrapResource(t, f, "project", "project-b", "", map[string]any{"name": "B"})
	saveBootstrapResource(t, f, "agent", "foreign", "project-b", map[string]any{"projectId": "project-b", "role": "main"})
	saveBootstrapResource(t, f, "message", "secret", "foreign", map[string]any{"agentId": "foreign", "role": "user", "content": "private foreign transcript"})
	vars["agentId"] = "foreign"
	response := f.query(t, bootstrapTestQuery, vars)
	if response["errors"] == nil || !strings.Contains(fmt.Sprint(response["errors"]), "agent does not belong to project") || !strings.Contains(fmt.Sprint(response["errors"]), "RESOURCE_UNAVAILABLE") {
		t.Fatalf("cross-project selection accepted: %v", response)
	}
	if strings.Contains(fmt.Sprint(response), "private foreign transcript") {
		t.Fatal("cross-project transcript leaked")
	}
	vars["agentId"] = "missing"
	if response := f.query(t, bootstrapTestQuery, vars); response["errors"] == nil {
		t.Fatalf("unknown explicit agent silently fell back: %v", response)
	}
}

func TestConversationBootstrapDefaultExplicitChildAndApprover(t *testing.T) {
	f := bootstrapFixture(t)
	saveBootstrapResource(t, f, "project", "project", "", map[string]any{"name": "Project"})
	vars := map[string]any{"projectId": "project"}
	empty := requireData(t, f.query(t, bootstrapTestQuery, vars))["conversation"].(map[string]any)
	if empty["agent"] != nil || len(empty["messages"].([]any)) != 0 || len(empty["agentInputs"].([]any)) != 0 {
		t.Fatalf("invalid empty project bootstrap: %v", empty)
	}
	for _, item := range []struct{ id, role, parent string }{
		{"main", "main", ""}, {"child", "child", "main"}, {"approver", "approver", "main"},
	} {
		saveBootstrapResource(t, f, "agent", item.id, "project", map[string]any{
			"projectId": "project", "role": item.role, "parentId": item.parent, "summary": "not for agent list",
		})
		saveBootstrapResource(t, f, "message", "message-"+item.id, item.id, map[string]any{
			"agentId": item.id, "role": "user", "content": item.id,
		})
	}
	for _, id := range []string{"", "main", "child", "approver"} {
		t.Run("selection-"+id, func(t *testing.T) {
			vars["agentId"] = id
			data := requireData(t, f.query(t, bootstrapTestQuery, vars))["conversation"].(map[string]any)
			want := id
			if want == "" {
				want = "main"
			}
			selected := data["agent"].(map[string]any)
			if selected["id"] != want || selected["projectId"] != "project" {
				t.Fatalf("wrong selected agent: %v", selected)
			}
			if got := data["messages"].([]any); len(got) != 1 || got[0].(map[string]any)["content"] != want {
				t.Fatalf("wrong transcript: %v", got)
			}
			if want == "approver" && selected["role"] != "approver" {
				t.Fatal("bootstrap changed readonly approver role")
			}
			if selected["summary"] != "" {
				t.Fatal("bootstrap decoded selected agent's detail-only summary")
			}
			for _, row := range data["related"].([]any) {
				if row.(map[string]any)["summary"] != "" {
					t.Fatal("agent list loaded large summaries")
				}
			}
		})
	}
}

func TestConversationBootstrapRecentMessagesMatchPaginationAndKeepPendingQuestions(t *testing.T) {
	f := bootstrapFixture(t)
	saveBootstrapResource(t, f, "project", "project", "", map[string]any{"name": "Project"})
	saveBootstrapResource(t, f, "agent", "main", "project", map[string]any{"projectId": "project", "role": "main"})
	for index := 0; index < 105; index++ {
		id := fmt.Sprintf("message-%03d", index)
		saveBootstrapResource(t, f, "message", id, "main", map[string]any{
			"agentId": "main", "role": "user", "content": id,
			"attachments": []map[string]any{{"id": "attachment-" + id, "name": "image.png", "path": "uploads/image.png"}},
		})
		status := "answered"
		if index == 104 {
			status = "open"
		}
		saveBootstrapResource(t, f, "question", fmt.Sprintf("question-%03d", index), "main", map[string]any{
			"agentId": "main", "title": id, "status": status, "mode": "advisory",
		})
	}
	data := requireData(t, f.query(t, bootstrapTestQuery, map[string]any{"projectId": "project"}))["conversation"].(map[string]any)
	messages := data["messages"].([]any)
	if len(messages) != 100 {
		t.Fatalf("bootstrap history unbounded: %d", len(messages))
	}
	plain := requireData(t, f.query(t, `query{recentMessages(agentId:"main"){id role content attachments{id name path} activities{name} changes{id path}}}`, nil))["recentMessages"]
	if !reflect.DeepEqual(data["messages"], plain) {
		t.Fatal("bootstrap changed transcript ordering, attachments or file change projection")
	}
	beforeID := messages[len(messages)-1].(map[string]any)["id"]
	older := requireData(t, f.query(t, `query($before:String!){recentMessages(agentId:"main",beforeId:$before){id}}`, map[string]any{"before": beforeID}))["recentMessages"].([]any)
	if len(older) != 5 {
		t.Fatalf("pagination cursor lost messages: %v", older)
	}
	saveBootstrapResource(t, f, "message", "assistant", "main", map[string]any{"role": "assistant", "content": "An answer"})
	saveBootstrapResource(t, f, "message", "attachment-only", "main", map[string]any{"role": "user", "content": "\n"})
	prompts := `query($before:String!){recentMessages(agentId:"main",beforeId:$before,promptsOnly:true){id content}}`
	newest := requireData(t, f.query(t, prompts, map[string]any{"before": ""}))["recentMessages"].([]any)
	if len(newest) != 100 || newest[0].(map[string]any)["content"] != "message-104" || newest[99].(map[string]any)["id"] != beforeID {
		t.Fatal("prompt history included other transcript entries or skipped a prompt")
	}
	olderPrompts := requireData(t, f.query(t, prompts, map[string]any{"before": beforeID}))["recentMessages"].([]any)
	if len(olderPrompts) != 5 || olderPrompts[4].(map[string]any)["content"] != "message-000" {
		t.Fatalf("prompt history lost its older page: %v", olderPrompts)
	}
	questions := data["questions"].([]any)
	if len(questions) != 1 || questions[0].(map[string]any)["status"] != "open" {
		t.Fatalf("pending question lost beyond first page: %v", questions)
	}
	if questions[0].(map[string]any)["mode"] != "advisory" {
		t.Fatalf("pending question lost its continuation mode: %v", questions)
	}
	for field, selection := range map[string]string{"approvals": "id", "notes": "id", "usageSummary": "requestCount"} {
		response := f.query(t, `query{conversation(legacy:"project"){`+field+`{`+selection+`}}}`, nil)
		if response["errors"] == nil {
			t.Fatalf("heavy detail collection exposed in bootstrap: %s", field)
		}
	}
}

func TestConversationBootstrapOnlyBoundedActiveJobMetadataAndAllOpenQuestions(t *testing.T) {
	f := bootstrapFixture(t)
	saveBootstrapResource(t, f, "project", "project", "", map[string]any{"name": "Project"})
	saveBootstrapResource(t, f, "agent", "main", "project", map[string]any{"projectId": "project", "role": "main"})
	for index := 0; index < 105; index++ {
		id := fmt.Sprintf("job-%03d", index)
		saveBootstrapResource(t, f, "job", id, "main", map[string]any{
			"agentId": "main", "command": "test command", "status": "running",
			"timeoutMs": 5000, "output": "PRIVATE OUTPUT MUST NOT BE LOADED",
		})
		saveBootstrapResource(t, f, "question", fmt.Sprintf("open-%03d", index), "main", map[string]any{
			"agentId": "main", "status": "open", "title": "Pending question",
		})
	}
	for _, item := range []struct{ id, parent, status string }{
		{"completed", "main", "completed"}, {"foreign", "other", "running"},
	} {
		saveBootstrapResource(t, f, "job", item.id, item.parent, map[string]any{
			"agentId": item.parent, "status": item.status, "output": "PRIVATE OUTPUT MUST NOT BE LOADED",
		})
	}
	response := f.query(t, `query{conversation(legacy:"project"){
	 jobs{id command status output timeoutMs} questions{id status}
	}}`, nil)
	data := requireData(t, response)["conversation"].(map[string]any)
	single := requireData(t, f.query(t, `query{conversation(id:"main"){
	 jobs{id command status output timeoutMs} questions{id status}
	}}`, nil))["conversation"]
	if !reflect.DeepEqual(single, data) {
		t.Fatal("different active work for the same conversation")
	}
	jobs := data["jobs"].([]any)
	if len(jobs) != 100 {
		t.Fatalf("active metadata cap failed: %d", len(jobs))
	}
	for _, row := range jobs {
		job := row.(map[string]any)
		if job["status"] != "running" || job["output"] != "" || job["timeoutMs"] != float64(5000) {
			t.Fatalf("non-active job, output blob or missing timeout metadata: %v", job)
		}
	}
	if len(data["questions"].([]any)) != 105 {
		t.Fatal("open questions silently truncated")
	}
	if strings.Contains(fmt.Sprint(response), "PRIVATE OUTPUT MUST NOT BE LOADED") {
		t.Fatal("job output leaked through bootstrap")
	}
}

func TestCompactToolCommands(t *testing.T) {
	f := bootstrapFixture(t)
	seedBootstrapHistory(t, f, 3, 0, 0)
	const chat = "history-agent-0000"
	for _, c := range []struct{ id, role, name, wire string }{
		{"valid", "tool", "exec", `{"id":"a","name":"exec","arguments":{"command":"pwd","other":"hidden"},"wire":"hidden"}`},
		{"old", "tool", "exec_command", `{"id":"a","name":"exec_command","arguments":{"cmd":"ls"}}`},
		{"invalid", "tool", "exec", "{"},
		{"oversize", "tool", "exec", `{"id":"a","name":"exec","arguments":{"command":"` + strings.Repeat("x", 8192) + `"}}`},
		{"wrong-id", "tool", "exec", `{"id":"b","name":"exec","arguments":{"command":"hidden"}}`},
		{"wrong-tool", "tool", "exec", `{"id":"a","name":"humanize_text","arguments":{"command":"hidden"}}`},
		{"non-shell", "tool", "humanize_text", `{"id":"a","name":"humanize_text","arguments":{"command":"hidden"}}`},
		{"other", "assistant", "exec", `{"id":"a","name":"exec","arguments":{"command":"hidden"}}`},
	} {
		saveBootstrapResource(t, f, "message", c.id, chat, map[string]any{"role": c.role, "agentId": chat, "toolName": c.name, "wire": c.wire, "callId": "a", "toolCommand": "untrusted"})
	}
	result := requireData(t, f.query(t, `query{recentMessages(agentId:"history-agent-0000"){id ...Command}}
      fragment Command on Message{cmd:toolCommand}`, nil))["recentMessages"].([]any)
	want := map[string]any{"valid": "pwd", "old": "ls"}
	if len(result) != 8 {
		t.Fatal("missing messages", len(result))
	}
	for _, item := range result {
		m := item.(map[string]any)
		if got := m["cmd"]; got != want[m["id"].(string)] {
			t.Fatal("unexpected command for", m["id"], got)
		}
	}
}
