package webapi

import (
	"bytes"
	"context"
	"encoding/json"
	"net/http"
	"net/http/cookiejar"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/auth"
	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/codextest"
	"github.com/lklehnert/zentrale/internal/testssh"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

type echoProvider struct{}

func (echoProvider) Complete(_ context.Context, request providers.Request) (providers.Result, error) {
	if strings.Contains(request.System, "goal_completion_review") {
		return providers.Result{
			Text:       `{"status":"complete","reason":"Fixture finished","evidence":"The scripted response matches the fixture request"}`,
			UsageKnown: true,
		}, nil
	}

	return providers.Result{
		Text:         "Completed: " + request.Messages[len(request.Messages)-1].Content,
		UsageKnown:   true,
		InputTokens:  20,
		OutputTokens: 10,
	}, nil
}

// Exercise the real transport without a session. A route that silently
// falls back to the HTML shell must not count as a successful denial.
func TestProtectedEndpointsRequireSession(t *testing.T) {
	fixture := newAPIFixture(t)
	for _, target := range []string{
		"GET /events", "GET /private-chat", "GET /terminal/w", "POST /terminal/w",
		"GET /terminal/chat/a", "POST /terminal/chat/a",
		"GET /side/a", "HEAD /side/a", "GET /ide/w/s/", "PUT /ide/w/s/file",
		"GET /preview/w/s/8080", "PATCH /preview/w/s/8080/a/b",
		"GET /workspace-file/w", "GET /workspace-changes/a", "POST /workspace-changes/a",
		"GET /transcript-export/a", "GET /agent-ssh/a", "POST /agent-ssh/a",
		"GET /short-chat-knowledge/doc", "POST /short-chat-knowledge",
		"GET /attachments/a/f", "POST /attachments/a/f",
	} {
		method, path, _ := strings.Cut(target, " ")
		req, err := http.NewRequest(method, fixture.server.URL+path, nil)
		if err != nil {
			t.Fatal(err)
		}
		res, err := fixture.client.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		res.Body.Close()
		if res.StatusCode != http.StatusUnauthorized || !strings.Contains(res.Header.Get("Cache-Control"), "no-store") || res.Header.Get("X-Content-Type-Options") != "nosniff" {
			t.Errorf("%s: %s %v", target, res.Status, res.Header)
		}
	}
}

type gatedEchoProvider struct {
	started      chan<- struct{}
	continueTurn <-chan struct{}
}

func (provider gatedEchoProvider) Complete(ctx context.Context, request providers.Request) (providers.Result, error) {
	if !strings.Contains(request.System, "goal_completion_review") {
		close(provider.started)
		select {
		case <-ctx.Done():
			return providers.Result{}, ctx.Err()
		case <-provider.continueTurn:
		}
	}
	return (echoProvider{}).Complete(ctx, request)
}

type apiFixture struct {
	server *httptest.Server
	client *http.Client
	engine *agent.Engine
	ssh    *testssh.Server
}

func newAPIFixture(t testing.TB) *apiFixture {
	t.Helper()
	store, err := datastore.Open("")
	if err != nil {
		t.Fatal(err)
	}

	authentication, err := auth.New(store, "")
	if err != nil {
		t.Fatal(err)
	}

	engine, err := agent.NewWithVPN(store, echoProvider{}, func() (func(), error) { return func() {}, nil })
	if err != nil {
		t.Fatal(err)
	}
	engine.Remote.Connector.NativeSessionsForTests = true

	api := &Server{Store: store, Auth: authentication, Engine: engine, Frontend: t.TempDir()}
	handler, err := api.Handler()
	if err != nil {
		t.Fatal(err)
	}

	server := httptest.NewServer(handler)
	jar, err := cookiejar.New(nil)
	if err != nil {
		t.Fatal(err)
	}

	sshServer, err := testssh.Start()
	if err != nil {
		t.Fatal(err)
	}

	public, err := remote.DecodePublicKey(sshServer.PublicKey)
	if err != nil {
		t.Fatal(err)
	}

	if err := store.TrustSSHKey(public); err != nil {
		t.Fatal(err)
	}

	fixture := &apiFixture{server: server, client: &http.Client{Jar: jar}, engine: engine, ssh: sshServer}
	t.Cleanup(func() {
		server.Close()
		engine.Close()
		sshServer.Close()
		_ = store.Close()
	})

	return fixture
}

func (fixture *apiFixture) query(t testing.TB, query string, variables map[string]any) map[string]any {
	t.Helper()
	body, err := json.Marshal(map[string]any{"query": query, "variables": variables})
	if err != nil {
		t.Fatal(err)
	}

	response, err := fixture.client.Post(fixture.server.URL+"/graphql", "application/json", bytes.NewReader(body))
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()

	var result map[string]any
	if err := json.NewDecoder(response.Body).Decode(&result); err != nil {
		t.Fatal(err)
	}

	return result
}

func requireData(t testing.TB, result map[string]any) map[string]any {
	t.Helper()

	if result["errors"] != nil {
		t.Fatalf("GraphQL errors: %v", result["errors"])
	}

	data, ok := result["data"].(map[string]any)
	if !ok {
		t.Fatalf("missing GraphQL data: %v", result)
	}

	return data
}

func TestStaleTabCannotSendAsAnotherAccount(t *testing.T) {
	f := newAPIFixture(t)
	requireData(t, f.query(t, `mutation{setup(password:"correct test password",commitIdentity:{name:"Test Agent",email:"agent@example.test"})}`, nil))
	for _, path := range []string{"/graphql", "/attachments/other/chat-file"} {
		request, err := http.NewRequest(http.MethodPost, f.server.URL+path, strings.NewReader(`{"query":"mutation{createConversation{id}}"}`))
		if err != nil {
			t.Fatal(err)
		}
		request.Header.Set("Content-Type", "application/json")
		request.Header.Set("X-Zentrale-Account", "previous-account")
		resp, err := f.client.Do(request)
		if err != nil {
			t.Fatal(err)
		}
		resp.Body.Close()
		if resp.StatusCode != http.StatusConflict {
			t.Errorf("%s unexpected status %d", path, resp.StatusCode)
		}
	}
}

func TestCompleteAuthenticatedResourceAndAgentFlow(t *testing.T) {
	fixture := newAPIFixture(t)
	status := requireData(t, fixture.query(t, `query{status{needsSetup authenticated}}`, nil))["status"].(map[string]any)
	if status["needsSetup"] != true || status["authenticated"] != false {
		t.Fatal(status)
	}

	if fixture.query(t, `query{projects{id}}`, nil)["errors"] == nil {
		t.Fatal("resource access before authentication")
	}

	requireData(
		t,
		fixture.query(
			t,
			`mutation($password:String!){setup(password:$password,commitIdentity:{name:"Test Agent",email:"agent@example.test"})}`,
			map[string]any{
				"password": "correct test password",
			},
		),
	)
	key := requireData(t, fixture.query(t, `mutation{generateSSHKey{id publicKey}}`, nil))["generateSSHKey"].(map[string]any)
	if !strings.HasPrefix(key["publicKey"].(string), "ssh-mldsa44-ed25519 ") {
		t.Fatal("unexpected SSH public key")
	}
	compatible := requireData(t, fixture.query(t, `mutation{generateSSHKey(compatibility:true){publicKey}}`, nil))["generateSSHKey"].(map[string]any)
	if !strings.HasPrefix(compatible["publicKey"].(string), "ecdsa-sha2-nistp521 ") {
		t.Fatal("legacy SSH compatibility key unavailable")
	}

	machine := requireData(t, fixture.query(t, `mutation($input:MachineInput!){saveMachine(input:$input){id name jumps properties}}`, map[string]any{
		"input": map[string]any{
			"name": "Remote",

			"host": fixture.ssh.Host,
			"port": fixture.ssh.Port,

			"user": "developer",

			"keyId": key["id"],

			"sandbox": "none",
		},
	}))["saveMachine"].(map[string]any)
	if machine["jumps"] == nil || machine["properties"] == nil {
		t.Fatal("nil lists leaked through non-null schema")
	}

	const save = `mutation($input:ProjectInput!){saveProject(input:$input){id}}`
	for _, id := range []string{"", "never-created"} {
		rejectSettings(t, fixture, save, map[string]any{"input": map[string]any{"id": id, "name": "New", "machineIds": []any{machine["id"]}}})
	}
	existingWorkspace(t, fixture, "legacy", domain.InitialUserID)
	project := requireData(t, fixture.query(t, save, map[string]any{
		"input": map[string]any{
			"id":        "legacy",
			"name":      "Project",
			"directory": "/srv/project",
			"machineIds": []any{
				machine["id"],
			},
		},
	}))["saveProject"].(map[string]any)

	provider := requireData(t, fixture.query(t, `mutation($input:ProviderInput!){saveProvider(input:$input){id}}`, map[string]any{
		"input": map[string]any{"name": "Provider", "kind": "openai", "authMode": "device"},
	}))["saveProvider"].(map[string]any)

	if fixture.query(t, `query{providers{credential}}`, nil)["errors"] == nil {
		t.Fatal("provider credential exposed in output schema")
	}

	choice := domain.ModelChoice{ProviderID: provider["id"].(string), ModelID: "test-model"}
	model := domain.LanguageModel{
		ID:            choice.ModelID,
		ProviderID:    choice.ProviderID,
		Name:          "Test",
		ContextWindow: 128000,
	}
	if err := fixture.engine.Store.PublishModels(choice.ProviderID, model); err != nil {
		t.Fatal(err)
	}

	// Authentication is isolated in providerlogin's protocol tests; this fixture
	// exercises agent persistence and GraphQL without contacting a real account.
	if err := fixture.engine.Store.Patch("provider", choice.ProviderID, map[string]any{
		"authMode": "api",
	}); err != nil {
		t.Fatal(err)
	}

	if err := fixture.engine.SaveModelPresetPolicy(domain.ModelPresetPolicy{Presets: []domain.ModelChoice{choice}, Defaults: domain.ModelDefaults{Main: choice}}); err != nil {
		t.Fatal(err)
	}

	created := requireData(t, fixture.query(t, `mutation($projectId:String!,$name:String!){createConversation(workspaceId:$projectId,name:$name){id approverId}}`, map[string]any{
		"projectId": project["id"],
		"name":      "Main",
	}))["createConversation"].(map[string]any)

	if created["approverId"] != "" {
		t.Fatal("creating a project conversation started a separate reviewer", created)
	}
	started, continueTurn := make(chan struct{}), make(chan struct{})
	resumeTurn := sync.OnceFunc(func() { close(continueTurn) })
	defer resumeTurn()
	base := codextest.Responses(t, gatedEchoProvider{started: started, continueTurn: continueTurn})
	if err := fixture.engine.Store.Patch("provider", choice.ProviderID, map[string]any{"baseUrl": base}); err != nil {
		t.Fatal(err)
	}
	chat := requireData(t, fixture.query(t, `mutation{createConversation{id}}`, nil))["createConversation"].(map[string]any)
	headers := http.Header{}
	parsedURL, _ := http.NewRequest("GET", fixture.server.URL, nil)

	for _, cookie := range fixture.client.Jar.Cookies(parsedURL.URL) {
		headers.Add("Cookie", cookie.String())
	}

	connection, _, err := websocket.DefaultDialer.Dial("ws"+strings.TrimPrefix(fixture.server.URL, "http")+"/events", headers)
	if err != nil {
		t.Fatal(err)
	}
	defer connection.Close()

	submit := `mutation($agentId:String!,$id:String!,$text:String!,$mode:String!){submitInput(agentId:$agentId,id:$id,text:$text,mode:$mode){id status}}`
	variables := map[string]any{
		"agentId": chat["id"],
		"id":      "http-receipt",
		"text":    "Hello",
		"mode":    "steer",
	}

	for range 2 {
		receipt := requireData(t, fixture.query(t, submit, variables))["submitInput"].(map[string]any)
		if receipt["id"] != "http-receipt" {
			t.Fatal(receipt)
		}
	}
	select {
	case <-started:
	case <-time.After(5 * time.Second):
		t.Fatal("worker did not start", fixture.engine.RunState(chat["id"].(string)))
	}
	// A retiring older binary can still write this marker without an owner check.
	if err := fixture.engine.Store.Patch("agent", chat["id"].(string), map[string]any{"status": "interrupted", "error": "service shut down"}); err != nil {
		t.Fatal(err)
	}
	working := requireData(t, fixture.query(t,
		`query($id:String!){agent(id:$id){status error} conversation(id:$id){agent{status}}}`,
		map[string]any{"id": chat["id"]},
	))
	record := working["agent"].(map[string]any)
	if record["status"] != "running" || record["error"] != "" ||
		working["conversation"].(map[string]any)["agent"].(map[string]any)["status"] != "running" {
		t.Fatal("active worker appeared interrupted", working)
	}
	resumeTurn()

	_ = connection.SetReadDeadline(time.Now().Add(5 * time.Second))
	completed := false

	for !completed {
		var event struct {
			Type string `json:"type"`
			Data string `json:"data"`
		}
		if err := connection.ReadJSON(&event); err != nil {
			t.Fatal(err)
		}

		completed = event.Type == "agent_run" && strings.Contains(event.Data, `"phase":"idle"`)
	}

	data := requireData(
		t,
		fixture.query(
			t,
			`query($id:String!){messages(agentId:$id){role content} usage(agentId:$id){inputTokens outputTokens} agentInputs(agentId:$id){id status} agentRunState(agentId:$id){phase hostKey{publicKey}}}`,
			map[string]any{
				"id": chat["id"],
			},
		),
	)
	if len(data["messages"].([]any)) != 2 || len(data["usage"].([]any)) != 1 {
		t.Fatal(data)
	}

	if len(data["agentInputs"].([]any)) != 0 {
		t.Fatal("completed HTTP receipt remained pending", data)
	}

	goals := `query($id:String!){goal(agentId:$id){id objective origin status} goalReviews(agentId:$id){id status evidence}}`
	for _, id := range []any{created["id"], chat["id"]} {
		if data := requireData(t, fixture.query(t, goals, map[string]any{"id": id})); data["goal"] != nil || len(data["goalReviews"].([]any)) != 0 {
			t.Fatal("conversation unexpectedly inherited a goal or review", data)
		}
	}

	requireData(t, fixture.query(t, `mutation{logout}`, nil))

	if fixture.query(t, `query{projects{id}}`, nil)["errors"] == nil {
		t.Fatal("logout did not revoke access")
	}

	if fixture.query(t, `query{goal(agentId:"main"){id}}`, nil)["errors"] == nil {
		t.Fatal("goal access survived logout")
	}
}

func TestSetupRequiresCommitIdentityAndProtectsGlobalDefaults(t *testing.T) {
	fixture := newAPIFixture(t)
	if fixture.query(t, `query{commitIdentity{name email}}`, nil)["errors"] == nil {
		t.Fatal("unauthenticated identity read")
	}

	if fixture.query(t, `mutation{setup(password:"correct test password")}`, nil)["errors"] == nil {
		t.Fatal("setup accepted a missing commit identity")
	}

	if fixture.query(
		t,
		`mutation{setup(password:"correct test password",commitIdentity:{name:"Team",email:"invalid"})}`,
		nil,
	)["errors"] == nil {
		t.Fatal("setup accepted an invalid identity")
	}

	status := requireData(t, fixture.query(t, `query{status{needsSetup}}`, nil))["status"].(map[string]any)
	if status["needsSetup"] != true {
		t.Fatal("invalid identity consumed setup")
	}

	requireData(
		t,
		fixture.query(
			t,
			`mutation{setup(password:"correct test password",commitIdentity:{name:"First Team",email:"first@example.org"})}`,
			nil,
		),
	)
	identity := requireData(t, fixture.query(t, `query{commitIdentity{name email}}`, nil))["commitIdentity"].(map[string]any)
	if identity["name"] != "First Team" || identity["email"] != "first@example.org" {
		t.Fatal(identity)
	}

	requireData(
		t,
		fixture.query(t, `mutation{setCommitIdentity(input:{name:"Updated Team",email:"updated@example.org"})}`, nil),
	)

	if fixture.query(t, `mutation{setCommitIdentity(input:{name:"Incomplete"})}`, nil)["errors"] == nil {
		t.Fatal("invalid default update accepted")
	}

	identity = requireData(t, fixture.query(t, `query{commitIdentity{name email}}`, nil))["commitIdentity"].(map[string]any)
	if identity["name"] != "Updated Team" || identity["email"] != "updated@example.org" {
		t.Fatal(identity)
	}
}

func TestGraphQLRequestOriginAndContentType(t *testing.T) {
	fixture := newAPIFixture(t)
	body := []byte(`{"query":"mutation{setup(password:\"correct test password\",commitIdentity:{name:\"Test Agent\",email:\"agent@example.test\"})}"}`)
	request, err := http.NewRequest("POST", fixture.server.URL+"/graphql", bytes.NewReader(body))
	if err != nil {
		t.Fatal(err)
	}

	request.Header.Set("Content-Type", "application/json")
	request.Header.Set("Origin", "https://attacker.example")
	response, err := fixture.client.Do(request)
	if err != nil {
		t.Fatal(err)
	}

	_ = response.Body.Close()

	if response.StatusCode != http.StatusForbidden {
		t.Fatalf("cross-origin setup: %d", response.StatusCode)
	}

	response, err = fixture.client.Post(fixture.server.URL+"/graphql", "text/plain", bytes.NewReader(body))
	if err != nil {
		t.Fatal(err)
	}

	_ = response.Body.Close()

	if response.StatusCode != http.StatusUnsupportedMediaType {
		t.Fatal("non-JSON request accepted")
	}

}

func TestDepthChecksIncludeFragmentsAliasesAndCycles(t *testing.T) {
	for _, query := range []string{
		`query{projects{a{b{c{d}}}}}`,
		`query{projects{...Nested}} fragment Nested on Project {a{b{c{d}}}}`,
		`query{projects{...Cycle}} fragment Cycle on Project {...Cycle}`,
	} {
		if err := ValidateQuery(query, "", true); err == nil {
			t.Fatalf("unsafe query accepted: %s", query)
		}
	}

	if err := ValidateQuery(`query{pools{machines{properties}}}`, "", true); err != nil {
		t.Fatal(err)
	}

	aliases := "query{"

	for range 21 {
		aliases += "status{authenticated} "
	}

	if err := ValidateQuery(aliases+"}", "", true); err == nil {
		t.Fatal("root field budget not enforced")
	}

	if err := ValidateQuery(`query{...Fields} fragment Fields on Query {projects{id}}`, "", false); err == nil {
		t.Fatal("fragment bypassed authentication")
	}
}

func TestProviderDiscoveryDefaultsMetadataAndAgentModelSnapshots(t *testing.T) {
	fixture := newAPIFixture(t)
	catalog := httptest.NewServer(http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
		if request.Method != http.MethodGet || request.URL.Path != "/models" {
			t.Error("catalog was not discovered from the account")
		}

		if request.Header.Get("Authorization") != "Bearer account-secret" {
			t.Error("catalog request lost account credential")
		}

		_, _ = writer.Write([]byte(`{"data":[{"id":"main-model","context_length":128000},{"id":"approver-model","context_length":64000},{"id":"text-embedding-model"}]}`))
	}))
	defer catalog.Close()

	requireData(
		t,
		fixture.query(
			t,
			`mutation{setup(password:"correct test password",commitIdentity:{name:"Test Agent",email:"agent@example.test"})}`,
			nil,
		),
	)
	result := requireData(t, fixture.query(t, `mutation($input:ProviderInput!){saveProvider(input:$input){id}}`, map[string]any{
		"input": map[string]any{
			"id":         "account",
			"name":       "Account",
			"kind":       "openai",
			"baseUrl":    catalog.URL,
			"credential": "account-secret",
		},
	}))
	if result["saveProvider"] == nil {
		t.Fatal("provider required a model during configuration")
	}

	requireData(t, fixture.query(t, `mutation{refreshModels(providerId:"account")}`, nil))
	models := requireData(
		t,
		fixture.query(t, `query{models(providerId:"account"){id} providers{connected modelCount}}`, nil),
	)
	if len(models["models"].([]any)) != 2 {
		t.Fatalf("non-language models leaked into catalog: %+v", models)
	}

	gpuAccount := requireData(t, fixture.query(t,
		`mutation{saveProvider(input:{id:"gpu",kind:"fal",name:"GPU",credential:"test-secret"}){catalogStatus connected}}`, nil),
	)["saveProvider"].(map[string]any)
	if gpuAccount["catalogStatus"] != "external" || gpuAccount["connected"] != true {
		t.Fatalf("GPU account = %+v", gpuAccount)
	}
	choices := []struct {
		input  string
		model  string
		space  string
		target string
	}{
		{`{model:{providerId:"account",modelId:"main-model"}}`, "main-model", "", ""},
		{`{hosted:{providerId:"gpu",modelId:"jialinyyzz/humanizer",target:"team/writer"}}`, "", "", "team/writer"},
		{`{spaceUrl:"https://writer-demo.hf.space/",spaceEndpoint:"/predict",useHuggingFaceAccount:true,spaceBatch:true}`, "", "https://writer-demo.hf.space", ""},
		{`{}`, "", "", ""},
	}
	for _, choice := range choices {
		requireData(t, fixture.query(t, `mutation{setHumanizer(input:`+choice.input+`)}`, nil))
		settings := requireData(t, fixture.query(t, `query{humanizerSettings{model{modelId} hosted{target} spaceUrl}}`, nil))["humanizerSettings"].(map[string]any)
		if settings["spaceUrl"] != choice.space || settings["model"].(map[string]any)["modelId"] != choice.model ||
			settings["hosted"].(map[string]any)["target"] != choice.target {
			t.Fatalf("Humanizer settings = %+v", settings)
		}
	}

	if fixture.query(t, `query{providers{oauth}}`, nil)["errors"] == nil {
		t.Fatal("OAuth token schema exposed")
	}

	const releases = `mutation($revision:Int!,$main:String!,$review:String!){
        setModelPresetPolicy(revision:$revision,presets:[{providerId:"account",modelId:"main-model"},{providerId:"account",modelId:"approver-model"}],
            defaults:{main:{providerId:"account",modelId:$main},approver:{providerId:"account",modelId:$review}})}`
	save := func(revision int, main, review string) map[string]any {
		return fixture.query(t, releases, map[string]any{"revision": revision, "main": main, "review": review})
	}
	requireData(t, save(0, "main-model", "approver-model"))
	if save(1, "invented", "approver-model")["errors"] == nil || save(1, "main-model", "invented")["errors"] == nil {
		t.Fatal("unavailable default accepted")
	}

	if err := fixture.engine.Store.Save("project", "project", "", domain.Project{
		ID:   "project",
		Name: "Project",
	}); err != nil {
		t.Fatal(err)
	}

	created := requireData(
		t,
		fixture.query(t, `mutation{createConversation(workspaceId:"project",name:"Agent"){id modelId approverId}}`, nil),
	)["createConversation"].(map[string]any)
	if created["modelId"] != "main-model" {
		t.Fatal(created)
	}

	if created["approverId"] != "" {
		t.Fatal("the reviewer should be managed by Codex")
	}
	reviewer, err := fixture.engine.ConversationModels(created["id"].(string))
	if err != nil || reviewer.Approver.ModelID != "approver-model" {
		t.Fatal("the reviewer model default was lost", reviewer, err)
	}

	requireData(t, save(1, "approver-model", "main-model"))
	current := requireData(
		t,
		fixture.query(t, `query($id:String!){agent(id:$id){modelId}}`, map[string]any{
			"id": created["id"],
		}),
	)["agent"].(map[string]any)
	if current["modelId"] != "main-model" {
		t.Fatal("changing defaults rewrote a running conversation's model")
	}

	requireData(
		t,
		fixture.query(
			t,
			`mutation{saveModelMetadata(providerId:"account",modelId:"main-model",input:{contextWindow:200000,inputPrice:2,outputPrice:10,cachedPrice:0.2,pricesKnown:true})}`,
			nil,
		),
	)
	requireData(t, fixture.query(t, `mutation{refreshModels(providerId:"account")}`, nil))
	metadata := requireData(
		t,
		fixture.query(
			t,
			`query{model(providerId:"account",modelId:"main-model"){contextWindow inputPrice metadataEstimated}}`,
			nil,
		),
	)["model"].(map[string]any)
	if metadata["contextWindow"] != float64(200000) ||
		metadata["inputPrice"] != float64(2) ||
		metadata["metadataEstimated"] != true {
		t.Fatalf("explicit metadata lost on refresh: %+v", metadata)
	}

	requireData(t, fixture.query(t, `mutation{disconnectProvider(providerId:"account")}`, nil))
	models = requireData(
		t,
		fixture.query(t, `query{models(providerId:"account"){id} providers{connected modelCount}}`, nil),
	)
	if len(models["models"].([]any)) != 0 {
		t.Fatal("disconnected account still offers stale models")
	}
}
