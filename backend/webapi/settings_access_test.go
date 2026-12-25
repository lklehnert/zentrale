package webapi

import (
	"fmt"
	"net/http"
	"net/http/cookiejar"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/domain"
)

func settingsAccounts(t *testing.T) (*apiFixture, *apiFixture, string) {
	t.Helper()
	admin := newAPIFixture(t)
	requireData(t, admin.query(t, `mutation{setup(username:"alice",password:"alice test password",commitIdentity:{name:"Alice",email:"alice@example.org"})}`, nil))
	user := requireData(t, admin.query(t, `mutation{saveUser(input:{username:"bob",role:"user"},password:"bob test password"){id}}`, nil))["saveUser"].(map[string]any)

	jar, err := cookiejar.New(nil)
	if err != nil {
		t.Fatal(err)
	}
	bob := *admin
	bob.client = &http.Client{Jar: jar}
	requireData(t, bob.query(t, `mutation{login(username:"bob",password:"bob test password")}`, nil))
	return admin, &bob, user["id"].(string)
}

func rejectSettings(t *testing.T, fixture *apiFixture, query string, vars map[string]any) {
	t.Helper()
	if result := fixture.query(t, query, vars); result["errors"] == nil {
		t.Fatalf("expected rejection: %s: %v", query, result)
	}
}

func TestFileShareSettingsAreAdminOnly(t *testing.T) {
	admin, bob, bobID := settingsAccounts(t)
	const query = `{fileShares{id restricted userIds}}`
	const save = `mutation($input:FileShareConfigInput!){saveFileShare(input:$input){id restricted userIds}}`
	const check = `mutation($input:FileShareConfigInput!,$userId:String){checkFileShare(input:$input,userId:$userId){entries}}`
	vars := map[string]any{"input": map[string]any{
		"name": "Team documents", "protocol": "webdav", "endpoint": "https://files.example.org", "root": "/",
		"restricted": true, "userIds": []string{bobID},
	}}

	rejectSettings(t, bob, query, nil)
	rejectSettings(t, bob, save, vars)
	rejectSettings(t, bob, check, vars)
	rejectSettings(t, admin, check, vars) // The signed-in admin is not in this draft's grant.

	data := requireData(t, admin.query(t, save, vars))["saveFileShare"].(map[string]any)
	if !data["restricted"].(bool) || len(data["userIds"].([]any)) != 1 || data["userIds"].([]any)[0] != bobID {
		t.Fatalf("grant not returned by the admin API: %v", data)
	}
}

// Model a previously migrated workspace. Its owner can still manage it
// without receiving permission to create new instances of the old type.
func existingWorkspace(t *testing.T, admin *apiFixture, id, owner string) {
	t.Helper()
	p := domain.Project{ID: id, Name: "Existing work", OwnerID: owner, ManagedWorkspace: true}
	if err := admin.engine.Store.Save("project", id, "", p); err != nil {
		t.Fatal(err)
	}
}

func TestPersonalIdentityAndTargetGrants(t *testing.T) {
	admin, bob, bobID := settingsAccounts(t)
	const identityQuery = `{commitIdentity{name email}}`
	if got := requireData(t, bob.query(t, identityQuery, nil))["commitIdentity"].(map[string]any)["name"]; got != "" {
		t.Fatalf("another user's commit identity was returned: %v", got)
	}
	requireData(t, bob.query(t, `mutation{setCommitIdentity(input:{name:"Bob",email:"bob@example.org"})}`, nil))
	if got := requireData(t, admin.query(t, identityQuery, nil))["commitIdentity"].(map[string]any)["name"]; got != "Alice" {
		t.Fatalf("initial identity changed: %v", got)
	}
	if got, err := admin.engine.ProjectCommitIdentity(domain.Project{OwnerID: bobID}); err != nil || got.Name != "Bob" {
		t.Fatalf("project did not use owner's identity: %+v %v", got, err)
	}

	store := admin.engine.Store
	for _, machine := range []domain.Machine{{ID: "allowed", Name: "Allowed", WorkspaceRoot: "/work"}, {ID: "other", Name: "Other", WorkspaceRoot: "/work"}} {
		if err := store.Save("machine", machine.ID, "", machine); err != nil {
			t.Fatal(err)
		}
	}
	const targetsQuery = `{executionTargets{id kind}}`
	if targets := requireData(t, bob.query(t, targetsQuery, nil))["executionTargets"].([]any); len(targets) != 0 {
		t.Fatal("ungranted targets are visible", targets)
	}
	const saveProject = `mutation($id:String!,$machine:String!){saveProject(input:{id:$id,name:"Work",managedWorkspace:true,machineIds:[$machine]}){id}}`
	const grants = `mutation($id:String!,$targets:[String!]!){setTargetGrants(userId:$id,targets:$targets)}`
	requested := map[string]any{"id": bobID, "targets": []string{"machine:allowed"}}
	rejectSettings(t, bob, grants, requested)
	rejectSettings(t, bob, saveProject, map[string]any{"id": "bob-work", "machine": "allowed"})
	requireData(t, admin.query(t, grants, requested))
	targets := requireData(t, bob.query(t, targetsQuery, nil))["executionTargets"].([]any)
	if len(targets) != 1 || targets[0].(map[string]any)["id"] != "allowed" {
		t.Fatal("incorrect grant listing", targets)
	}
	rejectSettings(t, bob, saveProject, map[string]any{"id": "bob-work", "machine": "allowed"})
	existingWorkspace(t, admin, "bob-work", bobID)
	rejectSettings(t, bob, saveProject, map[string]any{"id": "bob-work", "machine": "other"})
	requireData(t, bob.query(t, saveProject, map[string]any{"id": "bob-work", "machine": "allowed"}))
	rejectSettings(t, bob, `mutation{moveProject(projectId:"bob-work",machineId:"other")}`, nil)
	requireData(t, admin.query(t, grants, map[string]any{"id": bobID, "targets": []string{}}))
	rejectSettings(t, bob, saveProject, map[string]any{"id": "bob-new", "machine": "allowed"})
	requireData(t, bob.query(t, saveProject, map[string]any{"id": "bob-work", "machine": "allowed"}))
}

func TestConversationTargetInventory(t *testing.T) {
	admin, bob, id := settingsAccounts(t)
	store := admin.engine.Store
	save := func(kind, id string, value any) {
		t.Helper()
		if err := store.Save(kind, id, "", value); err != nil {
			t.Fatal(err)
		}
	}
	save("machine", "personal", domain.Machine{ID: "personal", OwnerID: id})
	save("machine", "unreleased", domain.Machine{ID: "unreleased"})
	save("machine", "foreign", domain.Machine{ID: "foreign", OwnerID: domain.InitialUserID})
	save("machine", "jump", domain.Machine{ID: "jump", JumpHostOnly: true, OwnerID: id})
	save("pool", "inherited", domain.Pool{ID: "inherited", Sandbox: "bwrap", OwnerID: id, Machines: []domain.Machine{{ID: "ineligible"}}})
	save("pool", "shared", domain.Pool{ID: "shared", Sandbox: "bwrap", Machines: []domain.Machine{{ID: "usable", Sandbox: "microvm"}}})
	for n := 0; n < 100; n++ {
		name := fmt.Sprintf("custom-%d", n)
		save("machine", name, domain.Machine{ID: name, OwnerID: id, MicroVMCommand: "custom"})
	}
	requireData(t, admin.query(t, `mutation($id:String!){setTargetGrants(userId:$id,targets:["pool:shared"])}`, map[string]any{"id": id}))
	admin.engine.Close() // Quiesce periodic readers before sampling the store-wide counter.
	before := store.ReadQueryCount()
	got := requireData(t, bob.query(t, `{conversationTargets{id kind}}`, nil))["conversationTargets"].([]any)
	if n := store.ReadQueryCount() - before; n > 3 {
		t.Fatalf("inventory costs %d queries", n)
	}
	if len(got) != 2 || got[0].(map[string]any)["id"] != "personal" || got[1].(map[string]any)["id"] != "shared" {
		t.Fatalf("unexpected chat targets %v", got)
	}
	globals := requireData(t, bob.query(t, `{conversationTargets(globalOnly:true){id}}`, nil))["conversationTargets"].([]any)
	if len(globals) != 1 || globals[0].(map[string]any)["id"] != "shared" {
		t.Fatalf("global inventory returned personal machines: %v", globals)
	}
}

func TestPersonalResourcesBelongToTheirAccountAndSharedProject(t *testing.T) {
	admin, bob, bobID := settingsAccounts(t)
	store := admin.engine.Store
	const scopeLists = `{providers(personal:true){id} machines(personal:true){id} sshKeys(personal:true){id}}`
	const saveMachine = `mutation($key:Int!){saveMachine(input:{name:"Bob's host",host:"127.0.0.1",port:22,user:"bob",keyId:$key,sandbox:"auto"}){id ownerId}}`
	globalKey := requireData(t, admin.query(t, `mutation{generateSSHKey{id}}`, nil))["generateSSHKey"].(map[string]any)["id"]
	privateKey := requireData(t, bob.query(t, `mutation{generateSSHKey(personal:true){id}}`, nil))["generateSSHKey"].(map[string]any)["id"]
	rejectSettings(t, bob, saveMachine, map[string]any{"key": globalKey})
	rejectSettings(t, admin, saveMachine, map[string]any{"key": privateKey})
	machine := requireData(t, bob.query(t, saveMachine, map[string]any{"key": privateKey}))["saveMachine"].(map[string]any)
	if machine["ownerId"] != bobID {
		t.Fatal(machine)
	}
	vars := map[string]any{"id": machine["id"], "key": privateKey}
	rejectSettings(t, admin, `mutation($id:String!){testMachine(id:$id){connected}}`, vars)
	rejectSettings(t, admin, `mutation($key:Int!){renameSSHKey(id:$key,name:"Other owner's key")}`, vars)
	ownerView := requireData(t, bob.query(t, scopeLists, nil))
	if got := ownerView["machines"].([]any); len(got) != 1 || got[0].(map[string]any)["id"] != machine["id"] {
		t.Fatal(ownerView)
	}
	for kind, value := range requireData(t, admin.query(t, scopeLists, nil)) {
		if len(value.([]any)) != 0 {
			t.Fatal("private resource leaked to an administrator", kind, value)
		}
	}

	catalog := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		t.Error("a personal provider must not reach loopback")
	}))
	defer catalog.Close()
	const saveProvider = `mutation($base:String!){saveProvider(input:{name:"Bob's model account",kind:"openai",baseUrl:$base,credential:"test-secret"}){id ownerId}}`
	provider := requireData(t, bob.query(t, saveProvider, map[string]any{"base": catalog.URL}))["saveProvider"].(map[string]any)
	providerID := provider["id"].(string)
	if provider["ownerId"] != bobID {
		t.Fatal(provider)
	}
	// Await the blocked background refresh before publishing the two
	// fixtures, so its failure cannot overwrite the ready state.
	deadline := time.Now().Add(5 * time.Second)
	for {
		var current domain.Provider
		if err := store.Load("provider", providerID, &current); err != nil {
			t.Fatal(err)
		}
		if current.CatalogStatus == "error" {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("expected blocked local provider", current.CatalogStatus)
		}
		time.Sleep(5 * time.Millisecond)
	}
	const model = "private-model"
	if err := store.PublishModels(providerID, domain.LanguageModel{ID: model, Name: "Private model", ReasoningLevels: []string{"low", "high"}}, domain.LanguageModel{ID: "unshared-model", Name: "Unshared model"}); err != nil {
		t.Fatal(err)
	}
	if err := admin.engine.SaveModelPresetPolicy(agent.ModelPresetPolicy{}); err != nil {
		t.Fatal(err)
	}
	const createProject = `mutation($machine:String!){saveProject(input:{id:"private-work",name:"Private resources",managedWorkspace:true,machineIds:[$machine]}){id}}`
	rejectSettings(t, bob, createProject, map[string]any{"machine": machine["id"]})
	existingWorkspace(t, admin, "private-work", bobID)
	requireData(t, bob.query(t, createProject, map[string]any{"machine": machine["id"]}))

	const createConversation = `mutation($project:String!,$model:ModelChoiceInput!){createConversation(workspaceId:$project,name:"Private model",choice:$model){id providerId modelId}}`
	vars = map[string]any{"project": "private-work", "model": domain.ModelChoice{ProviderID: providerID, ModelID: model, ReasoningLevel: "high"}}
	for _, account := range []*apiFixture{bob, admin} {
		conversation := requireData(t, account.query(t, createConversation, vars))["createConversation"].(map[string]any)
		if account == bob {
			requireData(t, bob.query(t, `mutation($id:String!){setConversationShare(agentId:$id,username:"alice",permission:"editor",related:true)}`, map[string]any{"id": conversation["id"]}))
		}
		if conversation["providerId"] != providerID || conversation["modelId"] != model {
			t.Fatal(conversation)
		}
	}
	seedAccessibleProject(t, store, "unrelated")
	vars["project"] = "unrelated"
	rejectSettings(t, admin, createConversation, vars)
	rejectSettings(t, admin, `query($id:String!){models(providerId:$id){name}}`, map[string]any{"id": providerID})
	// Only the linked account is visible through this shared workspace.
	const options = `{modelProviders(projectId:"private-work"){id personal}}`
	if err := store.Save("provider", "hidden-personal", "", domain.Provider{ID: "hidden-personal", OwnerID: bobID, Kind: "openai", Connected: true, ModelCount: 1}); err != nil {
		t.Fatal(err)
	}
	for _, viewer := range []*apiFixture{bob, admin} {
		providers := requireData(t, viewer.query(t, options, nil))["modelProviders"].([]any)
		found := map[any]bool{}
		for _, raw := range providers {
			p := raw.(map[string]any)
			if p["personal"] == true {
				found[p["id"]] = true
			}
		}
		if !found[providerID] || found["hidden-personal"] != (viewer == bob) {
			t.Fatalf("wrong provider visibility %v", found)
		}
	}
	sharedModels := requireData(t, admin.query(t, `query($id:String!){models(providerId:$id,projectId:"private-work"){id}}`, map[string]any{"id": providerID}))["models"].([]any)
	if len(sharedModels) != 1 || sharedModels[0].(map[string]any)["id"] != model {
		t.Fatal("collaborator should see only the configured project model", sharedModels)
	}
	rejectSettings(t, admin, createConversation, map[string]any{
		"project": "private-work", "model": domain.ModelChoice{ProviderID: providerID, ModelID: "unshared-model"},
	})
	rejectSettings(t, admin, `mutation($id:String!){deleteResource(kind:"provider",id:$id)}`, map[string]any{"id": providerID})
	rejectSettings(t, admin, `mutation($id:String!){disconnectProvider(providerId:$id)}`, map[string]any{"id": providerID})

	// Even a lookup already in flight cannot use a stale owner after transfer.
	if err := store.Patch("project", "private-work", map[string]any{"ownerId": domain.InitialUserID}); err != nil {
		t.Fatal(err)
	}
	listed, err := store.ModelProviders(t.Context(), bobID, domain.InitialUserID, "private-work")
	if err != nil {
		t.Fatal(err)
	}
	for _, p := range listed {
		if p["personal"] == true {
			t.Fatal("stale personal model source after transfer", p)
		}
	}
}

func TestReadOnlyProjectMemberCanFollowButCannotAct(t *testing.T) {
	admin, bob, _ := settingsAccounts(t)
	store := admin.engine.Store
	seedAccessibleProject(t, store, "readonly-project", "readonly-agent")
	if err := store.Save("job", "job-1", "readonly-agent", domain.Job{ID: "job-1", AgentID: "readonly-agent", Status: "running"}); err != nil {
		t.Fatal(err)
	}
	if err := store.Save("question", "question-1", "readonly-agent", domain.Question{ID: "question-1", AgentID: "readonly-agent", Status: "open"}); err != nil {
		t.Fatal(err)
	}
	const membership = `mutation($mode:String!){setConversationShare(agentId:"readonly-agent",username:"bob",permission:$mode,related:true)}`
	requireData(t, admin.query(t, membership, map[string]any{"mode": "reader"}))
	for _, q := range []string{`{project(id:"readonly-project"){permission}}`, `{projects{permission}}`} {
		roles := requireData(t, bob.query(t, q, nil))
		if !strings.Contains(fmt.Sprint(roles), "permission:reader") {
			t.Fatalf("missing reader role: %v", roles)
		}
	}
	rejectSettings(t, bob, `{conversationShares(agentId:"readonly-agent"){username}}`, nil)
	people := requireData(t, admin.query(t, `{conversationShares(agentId:"readonly-agent"){username permission}}`, nil))
	if !strings.Contains(fmt.Sprint(people), "permission:reader username:bob") {
		t.Fatal(people)
	}
	const transcript = `{conversationBootstrap(projectId:"readonly-project",agentId:"readonly-agent"){agent{id} jobs{id status} questions{id status}}}`
	requireData(t, bob.query(t, transcript, nil))
	socket := openReadOnlyPushProtocolV1(t, bob)
	if err := socket.WriteJSON(socketQueryRequest{Type: "subscribe", RequestID: "reader", Query: transcript}); err != nil {
		t.Fatal(err)
	}
	requireData(t, readReadOnlyPushProtocolV1(t, socket, "reader"))
	checks := []string{
		`mutation{stopJob(id:"job-1")}`,
		`mutation{answerQuestion(id:"question-1",answer:"choice",status:"answered")}`,
		`mutation{prompt(agentId:"readonly-agent",text:"Do something")}`,
		`mutation{branchConversation(agentId:"readonly-agent",messageId:"message"){id}}`,
		`mutation{deleteResource(kind:"agent",id:"readonly-agent",stopRunning:true)}`,
		`mutation{renameAgent(agentId:"readonly-agent",name:"Changed")}`,
		`mutation{startEditor(projectId:"readonly-project"){error}}`,
	}
	for _, query := range checks {
		rejectSettings(t, bob, query, nil)
	}
	response, err := bob.client.Get(bob.server.URL + "/side/readonly-agent")
	if err != nil {
		t.Fatal(err)
	}
	response.Body.Close()
	if response.StatusCode != http.StatusNotFound {
		t.Fatalf("read-only user could open a side session: %d", response.StatusCode)
	}
	for _, action := range []string{"commit", "push"} {
		request, err := http.NewRequest(http.MethodPost, bob.server.URL+"/workspace-changes/readonly-agent",
			strings.NewReader(`{"action":"`+action+`","repository":"."}`))
		if err != nil {
			t.Fatal(err)
		}
		request.Header.Set("Content-Type", "application/json")
		response, err := bob.client.Do(request)
		if err != nil {
			t.Fatal(err)
		}
		response.Body.Close()
		if response.StatusCode != http.StatusNotFound {
			t.Fatalf("read-only user reached Git %s: %d", action, response.StatusCode)
		}
	}
	requireData(t, admin.query(t, membership, map[string]any{"mode": "editor"}))
	requireData(t, bob.query(t, `mutation{renameAgent(agentId:"readonly-agent",name:"Now writable")}`, nil))
}

func TestModelCatalogProjectionUsesOneSnapshot(t *testing.T) {
	admin, bob, _ := settingsAccounts(t)
	store := admin.engine.Store
	if err := store.Save("provider", "primary", "", domain.Provider{ID: "primary", Kind: "openai", Name: "Public label", Credential: "never-project"}); err != nil {
		t.Fatal(err)
	}
	var presets []domain.ModelChoice
	var discovered []domain.LanguageModel
	for i := range 100 {
		name := fmt.Sprintf("gpt-5.4-%d", i)
		presets = append(presets, domain.ModelChoice{ProviderID: "primary", ModelID: name})
		if i == 99 {
			continue
		} // Keep a saved entry even when the catalog changes.
		model := domain.LanguageModel{ID: name, Name: "Model " + name, ContextWindow: 8192}
		if i == 1 {
			model.ReasoningLevels = []string{"low", "high"}
		}
		discovered = append(discovered, model)
	}
	if err := store.PublishModels("primary", discovered...); err != nil {
		t.Fatal(err)
	}
	policy := agent.ModelPresetPolicy{Configured: true, Presets: presets, Defaults: domain.ModelDefaults{Main: presets[0]}}
	if err := store.SaveModelPolicy(policy); err != nil {
		t.Fatal(err)
	}
	const query = `{modelPresetPolicy{presets{modelId displayName providerKind providerName reasoningLevels contextWindow} defaults{main{displayName providerKind}}}}`
	rejectSettings(t, bob, query, nil)
	admin.engine.Close() // Quiesce periodic readers before sampling the store-wide counter.
	start := store.ReadQueryCount()
	result := requireData(t, admin.query(t, query, nil))["modelPresetPolicy"].(map[string]any)
	if n := store.ReadQueryCount() - start; n > 3 {
		t.Fatalf("100 models used %d reads", n)
	}
	rows := result["presets"].([]any)
	first := rows[0].(map[string]any)
	if len(rows) != 100 || first["providerKind"] != "openai" || first["displayName"] != "Model gpt-5.4-0" || first["contextWindow"] != float64(8192) || first["providerName"] != "Public label" || fmt.Sprint(first["reasoningLevels"]) != "[low medium high xhigh]" || fmt.Sprint(rows[1].(map[string]any)["reasoningLevels"]) != "[low high]" || rows[99].(map[string]any)["displayName"] != nil {
		t.Fatalf("unexpected metadata: %v %v %v", first, rows[1], rows[99])
	}
}

func TestReleaseOneModelUpdatesItsDefaultAndPreservesOtherModels(t *testing.T) {
	admin, bob, _ := settingsAccounts(t)
	store := admin.engine.Store
	if err := store.Save("provider", "provider", "", domain.Provider{ID: "provider", Kind: "openai"}); err != nil {
		t.Fatal(err)
	}
	const update = `mutation($revision:Int!,$presets:[ModelChoiceInput!]!,$defaults:ModelDefaultsInput!){setModelPresetPolicy(revision:$revision,presets:$presets,defaults:$defaults)}`
	a := domain.ModelChoice{ProviderID: "provider", ModelID: "a", ReasoningLevel: "low"}
	b := domain.ModelChoice{ProviderID: "provider", ModelID: "b", ReasoningLevel: "low"}
	save := func(revision int, presets []domain.ModelChoice, main domain.ModelChoice) {
		t.Helper()
		params := map[string]any{"revision": revision, "presets": presets, "defaults": domain.ModelDefaults{Main: main}}
		rejectSettings(t, bob, update, params)
		requireData(t, admin.query(t, update, params))
		rejectSettings(t, admin, update, params) // The same version cannot be published twice.
	}
	if err := store.PublishModels("provider", domain.LanguageModel{ID: "a", ReasoningLevels: []string{"low", "high"}}, domain.LanguageModel{ID: "b", ReasoningLevels: []string{"low", "high"}}); err != nil {
		t.Fatal(err)
	}
	save(0, []domain.ModelChoice{a, b}, a)
	high := a
	high.ReasoningLevel = "high"
	save(1, []domain.ModelChoice{a, b, high}, high)
	policy, err := admin.engine.ModelPresetPolicy()
	if err != nil || len(policy.Presets) != 2 || policy.Defaults.Main.ModelID != "a" || policy.Defaults.Main.ReasoningLevel != "high" || policy.Presets[0] != high {
		t.Fatal(policy, err)
	}
	save(2, []domain.ModelChoice{b}, domain.ModelChoice{})
	policy, err = admin.engine.ModelPresetPolicy()
	if err != nil || len(policy.Presets) != 1 || policy.Presets[0].ModelID != "b" || policy.Defaults.Main.ModelID != "" {
		t.Fatal(policy, err)
	}
}

func TestPersonalProviderDefaultsApplyOnlyWithinTheirOwnerScope(t *testing.T) {
	admin, bob, bobID := settingsAccounts(t)
	store := admin.engine.Store
	global := domain.ModelChoice{ProviderID: "shared-models", ModelID: "example", ReasoningLevel: "default"}
	private := domain.ModelChoice{ProviderID: "own-models", ModelID: "example", ReasoningLevel: "default"}
	foreign := domain.ModelChoice{ProviderID: "foreign-models", ModelID: "example", ReasoningLevel: "default"}
	for _, provider := range []domain.Provider{
		{ID: global.ProviderID, Kind: "litellm"},
		{ID: private.ProviderID, Kind: "litellm", OwnerID: domain.InitialUserID},
		{ID: foreign.ProviderID, Kind: "litellm", OwnerID: bobID},
	} {
		if err := store.Save("provider", provider.ID, "", provider); err != nil {
			t.Fatal(err)
		}
		window := 128000
		if provider.OwnerID != "" {
			window = 256000
		}
		model := domain.LanguageModel{ID: "example", ProviderID: provider.ID, ContextWindow: window}
		if err := store.PublishModels(provider.ID, model); err != nil {
			t.Fatal(err)
		}
	}
	globalDefaults := domain.ModelDefaults{Main: global, Approver: global}
	if err := admin.engine.SaveModelPresetPolicy(agent.ModelPresetPolicy{Presets: []domain.ModelChoice{global}, Defaults: globalDefaults}); err != nil {
		t.Fatal(err)
	}
	const set = `mutation($defaults:ModelDefaultsInput!){setPersonalModelDefaults(defaults:$defaults)}`
	rejectSettings(t, admin, set, map[string]any{"defaults": domain.ModelDefaults{Main: foreign}})
	requireData(t, admin.query(t, set, map[string]any{"defaults": domain.ModelDefaults{Main: private, Approver: private}}))
	const options = `{shortChatModelOptions{presets{providerId} defaults{main{providerId}}}}`
	for _, item := range []struct {
		viewer   *apiFixture
		provider string
		count    int
	}{{admin, private.ProviderID, 2}, {bob, global.ProviderID, 1}} {
		data := requireData(t, item.viewer.query(t, options, nil))["shortChatModelOptions"].(map[string]any)
		if len(data["presets"].([]any)) != item.count || data["defaults"].(map[string]any)["main"].(map[string]any)["providerId"] != item.provider {
			t.Fatal("incorrect short chat defaults", data)
		}
	}
	chat := requireData(t, admin.query(t, `mutation{createConversation{name id}}`, nil))["createConversation"].(map[string]any)
	choices, err := admin.engine.ConversationModels(chat["id"].(string))
	if err != nil || choices.Main != private || choices.Approver != private {
		t.Fatalf("short chat did not use personal defaults: %+v, %v", choices, err)
	}
	const chatContext = `query($id:String!){
		agent(id:$id){modelId contextWindow}
		conversation(id:$id){agent{contextWindow}}
		conversations{contextWindow}
	}`
	chatVariables := map[string]any{"id": chat["id"]}
	checkContext := func(limit float64) {
		t.Helper()
		data := requireData(t, admin.query(t, chatContext, chatVariables))
		if data["agent"].(map[string]any)["modelId"] != "" {
			t.Fatal("chat should inherit the default model", data)
		}
		for _, row := range []any{data["agent"], data["conversation"].(map[string]any)["agent"], data["conversations"].([]any)[0]} {
			if row.(map[string]any)["contextWindow"] != limit {
				t.Fatal("incorrect chat context window", data)
			}
		}
	}
	checkContext(256000)
	rejectSettings(t, bob, chatContext, chatVariables)

	project := domain.Project{ID: "defaults-project", OwnerID: domain.InitialUserID}
	if err := store.Save("project", project.ID, "", project); err != nil {
		t.Fatal(err)
	}
	seedAccessibleProject(t, store, project.ID, "first")
	if err := store.ShareConversation("first", project.Owner(), bobID, "editor", true); err != nil {
		t.Fatal(err)
	}
	const create = `mutation{createConversation(workspaceId:"defaults-project",name:"Test"){id providerId}}`
	const projectOptions = `{
		modelDefaults(projectId:"defaults-project"){main{providerId} approver{providerId}}
		conversationBootstrap(projectId:"defaults-project"){modelDefaults{main{providerId} approver{providerId}}}
	}`
	for _, item := range []struct {
		viewer   *apiFixture
		provider string
	}{{bob, global.ProviderID}, {admin, private.ProviderID}} {
		options := requireData(t, item.viewer.query(t, projectOptions, nil))
		for _, value := range []any{options["modelDefaults"], options["conversationBootstrap"].(map[string]any)["modelDefaults"]} {
			defaults := value.(map[string]any)
			for _, role := range []string{"main", "approver"} {
				if defaults[role].(map[string]any)["providerId"] != item.provider {
					t.Fatal("incorrect projected project default", defaults)
				}
			}
		}
		data := requireData(t, item.viewer.query(t, create, nil))["createConversation"].(map[string]any)
		if data["providerId"] != item.provider {
			t.Fatal("incorrect project default", data)
		}
	}
	if err := store.ClearModels(private.ProviderID); err != nil {
		t.Fatal(err)
	}
	if defaults, err := admin.engine.EffectiveModelDefaults(domain.InitialUserID); err != nil || defaults != globalDefaults {
		t.Fatalf("removed personal model did not fall back: %+v, %v", defaults, err)
	}
	checkContext(128000)
}

func TestOneConversationReleasePolicy(t *testing.T) {
	admin, bob, _ := settingsAccounts(t)
	store := admin.engine.Store
	if err := store.Save("provider", "account", "", domain.Provider{ID: "account", Name: "Example Provider", Kind: "openai"}); err != nil {
		t.Fatal(err)
	}
	var catalog []domain.LanguageModel
	for _, id := range []string{"chat-model", "project-model"} {
		catalog = append(catalog, domain.LanguageModel{ID: id, Name: "Example " + id, ReasoningLevels: []string{"low", "high"}})
	}
	if err := store.PublishModels("account", catalog...); err != nil {
		t.Fatal(err)
	}
	low := domain.ModelChoice{ProviderID: "account", ModelID: "chat-model", ReasoningLevel: "low"}
	high := low
	high.ReasoningLevel = "high"
	project := domain.ModelChoice{ProviderID: "account", ModelID: "project-model", ReasoningLevel: "low"}
	defaults := domain.ModelDefaults{Main: low, Approver: low}
	const policy = `mutation($revision:Int!,$presets:[ModelChoiceInput!]!,$defaults:ModelDefaultsInput!){setModelPresetPolicy(revision:$revision,presets:$presets,defaults:$defaults)}`
	const personal = `mutation($defaults:ModelDefaultsInput!){setPersonalModelDefaults(defaults:$defaults)}`
	chatPolicy := map[string]any{"revision": 0, "presets": []domain.ModelChoice{low, high}, "defaults": defaults}
	rejectSettings(t, bob, policy, chatPolicy)
	requireData(t, admin.query(t, policy, chatPolicy))
	rejectSettings(t, admin, `{modelPresetPolicy(scope:"project"){configured}}`, nil)
	personalHigh := map[string]any{"defaults": domain.ModelDefaults{Main: high}}
	rejectSettings(t, bob, personal, personalHigh)
	requireData(t, admin.query(t, personal, personalHigh))
	options := requireData(t, bob.query(t, `{shortChatModelOptions{presets{modelId displayName providerName} defaults{main{reasoningLevel displayName}}}}`, nil))["shortChatModelOptions"].(map[string]any)
	if len(options["presets"].([]any)) != 1 || options["defaults"].(map[string]any)["main"].(map[string]any)["reasoningLevel"] != "low" {
		t.Fatal("draft received incorrect released choices", options)
	}
	for _, value := range options["presets"].([]any) {
		preset := value.(map[string]any)
		if preset["displayName"] != "Example chat-model" || preset["providerName"] != "Example Provider" {
			t.Fatal("draft did not receive catalog names", preset)
		}
	}
	const createShort = `mutation($choice:ModelChoiceInput!){createConversation(choice:$choice){id modelId reasoningLevel}}`
	rejectSettings(t, bob, createShort, map[string]any{"choice": project})
	created := requireData(t, bob.query(t, createShort, map[string]any{"choice": high}))["createConversation"].(map[string]any)
	if created["reasoningLevel"] != "high" {
		t.Fatal("draft selection was not saved", created)
	}
	if got, err := admin.engine.EffectiveModelDefaults(domain.InitialUserID); err != nil || got.Main != high || got.Approver != low {
		t.Fatalf("incorrect personal override: %+v %v", got, err)
	}

	chat := requireData(t, bob.query(t, `mutation{createConversation(name:"Bob"){id}}`, nil))["createConversation"].(map[string]any)["id"].(string)
	const available = `query($id:String!){conversationModelPresets(agentId:$id){modelId reasoningLevel} conversationModels(agentId:$id){main{reasoningLevel displayName providerName}}}`
	vars := map[string]any{"id": chat}
	data := requireData(t, bob.query(t, available, vars))
	main := data["conversationModels"].(map[string]any)["main"].(map[string]any)
	if len(data["conversationModelPresets"].([]any)) != 1 || main["reasoningLevel"] != "low" || main["displayName"] != "Example chat-model" || main["providerName"] != "Example Provider" {
		t.Fatal("chat received incorrect scope or default", data)
	}
	rejectSettings(t, admin, available, vars)
	const choose = `mutation($id:String!,$choice:ModelChoiceInput!){setConversationModel(agentId:$id,role:"main",choice:$choice)}`
	rejectSettings(t, bob, choose, map[string]any{"id": chat, "choice": project})
	wrongLevel := low
	wrongLevel.ReasoningLevel = "xhigh"
	rejectSettings(t, bob, choose, map[string]any{"id": chat, "choice": wrongLevel})
	requireData(t, bob.query(t, choose, map[string]any{"id": chat, "choice": high}))
	// A stale editor must not overwrite newly released or revoked models.
	rejectSettings(t, admin, policy, map[string]any{"revision": 0, "presets": []domain.ModelChoice{}, "defaults": domain.ModelDefaults{}})
	requireData(t, admin.query(t, policy, map[string]any{"revision": 1, "presets": []domain.ModelChoice{low}, "defaults": defaults}))
	if got, err := admin.engine.EffectiveModelDefaults(domain.InitialUserID); err != nil || got.Main != high {
		t.Fatalf("changing a default revoked a supported personal level: %+v %v", got, err)
	}
	requireData(t, bob.query(t, choose, map[string]any{"id": chat, "choice": high}))
	implicit := low
	implicit.ReasoningLevel = ""
	requireData(t, bob.query(t, choose, map[string]any{"id": chat, "choice": implicit}))
	current := requireData(t, bob.query(t, available, vars))["conversationModels"].(map[string]any)
	if current["main"].(map[string]any)["reasoningLevel"] != "low" {
		t.Fatal("did not apply the per-model default", current)
	}
}

func TestVPNSettingsAreAdminOnly(t *testing.T) {
	admin, bob, _ := settingsAccounts(t)
	const query = `{vpnSettings{available configured state endpoint dns}}`
	rejectSettings(t, bob, query, nil)
	rejectSettings(t, bob, `mutation{configureVpn(action:"enable",profile:"private"){state}}`, nil)
	rejectSettings(t, admin, `{vpnSettings{profile privateKey}}`, nil)
	if s := requireData(t, admin.query(t, query, nil))["vpnSettings"].(map[string]any); s["available"] != false || s["state"] != "unavailable" {
		t.Fatal(s)
	}
}

// A provider and a model can both contain ':'. Their storage key alone
// cannot establish which account supplied a discovered model.
func TestCatalogMatchesAccountAndModelAcrossViews(t *testing.T) {
	admin, _, _ := settingsAccounts(t)
	store := admin.engine.Store
	put := func(kind, id, parent string, value any) {
		t.Helper()
		if err := store.Save(kind, id, parent, value); err != nil {
			t.Fatal(err)
		}
	}
	const detail = `{model(providerId:"lab",modelId:"eu:chat"){id name} models(providerId:"lab"){id}}`
	for _, id := range []string{"lab", "lab:eu"} {
		put("provider", id, "", domain.Provider{ID: id, Kind: "openai"})
	}
	if err := store.PublishModels("lab:eu", domain.LanguageModel{ID: "chat", ProviderID: "lab:eu", Name: "Other account"}); err != nil {
		t.Fatal(err)
	}
	selection := []domain.ModelChoice{{ProviderID: "lab", ModelID: "eu:chat"}}
	expectHidden := func() {
		t.Helper()
		got := requireData(t, admin.query(t, detail, nil))
		if got["model"] != nil || len(got["models"].([]any)) != 0 {
			t.Errorf("different catalog views: %v", got)
		}
	}
	expectHidden()
	shown, err := store.DescribeModels(t.Context(), selection)
	if err != nil || len(shown) != 1 || shown[0]["displayName"] != nil {
		t.Errorf("foreign model displayed %v %v", shown, err)
	}
	const release = `mutation{saveModelPolicy(providerId:"lab",input:{restricted:true,models:["eu:chat"]}){models}}`
	if admin.query(t, release, nil)["errors"] == nil {
		t.Error("foreign model accepted")
	}
	if err := store.PublishModels("lab", domain.LanguageModel{ID: "eu:chat", ProviderID: "lab", Name: "Own model"}); err != nil {
		t.Fatal(err)
	}
	requireData(t, admin.query(t, release, nil))
	own := requireData(t, admin.query(t, detail, nil))
	if own["model"].(map[string]any)["name"] != "Own model" || len(own["models"].([]any)) != 1 {
		t.Fatal(own)
	}
	other := requireData(t, admin.query(t, `{model(providerId:"lab:eu",modelId:"chat"){name}}`, nil))
	if other["model"].(map[string]any)["name"] != "Other account" {
		t.Fatal("one account replaced another", other)
	}
	for _, restriction := range []any{true, "maybe", 1} {
		put("model_policy", "lab", "lab", map[string]any{"restricted": restriction, "models": []string{}})
		expectHidden()
	}
}
