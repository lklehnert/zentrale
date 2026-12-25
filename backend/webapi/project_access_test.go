package webapi

import (
	"encoding/json"
	"maps"
	"net/http"
	"net/http/cookiejar"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

func TestMultiuserHTTPAccess(t *testing.T) {
	admin := newAPIFixture(t)
	requireData(t, admin.query(t, `mutation {setup(username:"alice",password:"correct test password",commitIdentity:{name:"Alice",email:"alice@example.org"})}`, nil))
	requireData(t, admin.query(t, `mutation {saveUser(input:{username:"bob",role:"user"},password:"bob test password"){id}}`, nil))
	seedAccessibleProject(t, admin.engine.Store, "private-project", "private-agent")
	if err := admin.engine.Store.Patch("agent", "private-agent", map[string]any{"status": "running"}); err != nil {
		t.Fatal(err)
	}

	jar, err := cookiejar.New(nil)
	if err != nil {
		t.Fatal(err)
	}
	bob := *admin
	bob.client = &http.Client{Jar: jar}
	requireData(t, bob.query(t, `mutation {login(username:"bob",password:"bob test password")}`, nil))

	reject := func(fixture *apiFixture, query string, variables map[string]any) {
		t.Helper()
		if errors, ok := fixture.query(t, query, variables)["errors"].([]any); !ok || len(errors) == 0 {
			t.Fatalf("expected rejection of %s; got %v", query, errors)
		}
	}
	reject(&bob, `{project(id:"private-project"){id}}`, nil)
	reject(&bob, `{agent(id:"private-agent"){id}}`, nil)
	reject(&bob, `{users{id}}`, nil)
	reject(&bob, `mutation {saveProject(input:{id:"bob-project",name:"Bob's project",managedWorkspace:true}){id}}`, nil)
	const activityQuery = `{activeProjectIds}`
	if ids := requireData(t, admin.query(t, activityQuery, nil))["activeProjectIds"].([]any); len(ids) != 1 || ids[0] != "private-project" {
		t.Fatalf("project owner did not see activity: %v", ids)
	}
	if ids := requireData(t, bob.query(t, activityQuery, nil))["activeProjectIds"].([]any); len(ids) != 0 {
		t.Fatalf("private project activity leaked: %v", ids)
	}

	chat := requireData(t, bob.query(t, `mutation {createConversation(name:"Bob's chat"){id approverId}}`, nil))["createConversation"].(map[string]any)
	const chatQuery = `query($id:String!){conversation(id:$id){agent{id name}}}`
	variables := map[string]any{"id": chat["id"]}
	requireData(t, bob.query(t, chatQuery, variables))
	reject(admin, chatQuery, variables)
	reject(admin, `query($id:String!){agent(id:$id){id}}`, variables)
	reject(&bob, `query($id:String!){agent(id:$id){id}}`, map[string]any{"id": chat["approverId"]})
	reject(&bob, chatQuery, map[string]any{"id": "private-agent"})
	requireData(t, admin.query(t, chatQuery, map[string]any{"id": "private-agent"}))

	checkDirectory := func(fixture *apiFixture, want map[string]string) {
		t.Helper()
		const query = `{conversationDirectory{id name projectId projectName}}`
		entries := requireData(t, fixture.query(t, query, nil))["conversationDirectory"].([]any)
		got := make(map[string]string, len(entries))
		for _, raw := range entries {
			entry := raw.(map[string]any)
			got[entry["id"].(string)] = entry["projectId"].(string)
		}
		if len(entries) != len(want) || !maps.Equal(got, want) {
			t.Fatalf("unexpected conversations in directory: %v, want %v", entries, want)
		}
	}
	chatID := chat["id"].(string)
	checkDirectory(admin, map[string]string{"private-agent": "private-project"})
	checkDirectory(&bob, map[string]string{chatID: ""})

	sshPath := admin.server.URL + "/agent-ssh/private-agent"
	checkSSHAccess := func(client *http.Client, url string, status int) map[string]any {
		t.Helper()
		response, err := client.Get(url)
		if err != nil {
			t.Fatal(err)
		}
		defer response.Body.Close()
		if response.StatusCode != status {
			t.Fatalf("SSH access returned HTTP %d; want %d", response.StatusCode, status)
		}
		var data map[string]any
		if err := json.NewDecoder(response.Body).Decode(&data); err != nil {
			t.Fatal(err)
		}
		return data
	}
	checkSSHAccess(bob.client, sshPath, http.StatusNotFound)
	chatSSH := admin.server.URL + "/agent-ssh/" + chatID
	checkSSHAccess(admin.client, chatSSH, http.StatusNotFound)
	public := checkSSHAccess(bob.client, chatSSH, http.StatusOK)
	if public["canEdit"] != true || public["publicKey"] == "" || public["publicKey"] != checkSSHAccess(bob.client, chatSSH, http.StatusOK)["publicKey"] {
		t.Fatal("missing or unstable conversation identity")
	}
	sshAccess := checkSSHAccess(admin.client, sshPath, http.StatusOK)
	key, _ := sshAccess["publicKey"].(string)
	if key == public["publicKey"] || !strings.HasPrefix(key, "ssh-mldsa44-ed25519 ") || sshAccess["canEdit"] != true {
		t.Fatal("expected a public hybrid key and owner access")
	}

	const protect = `mutation($id:String!){setConversationVPN(id:$id,required:true)}`
	reject(admin, protect, variables)
	requireData(t, bob.query(t, protect, variables))
	secured := requireData(t, bob.query(t, `query($id:String!){agent(id:$id){requireVpn}}`, variables))
	if secured["agent"].(map[string]any)["requireVpn"] != true {
		t.Fatal("missing VPN policy")
	}
	const pinMutation = `mutation($id:String!){setConversationPinned(id:$id,pinned:true)}`
	reject(admin, pinMutation, variables)
	reject(&bob, pinMutation, map[string]any{"id": chat["approverId"]})
	reject(admin, pinMutation, map[string]any{"id": "private-agent"})
	requireData(t, bob.query(t, pinMutation, variables))
	const historyQuery = `{pinned:conversations(pinned:true){id chatPinned} history:conversations(pinned:false){id}}`
	history := requireData(t, bob.query(t, historyQuery, nil))
	if pins := history["pinned"].([]any); len(pins) != 1 || pins[0].(map[string]any)["id"] != chat["id"] || pins[0].(map[string]any)["chatPinned"] != true {
		t.Fatalf("chat pin not persisted: %v", pins)
	}
	if other := history["history"].([]any); len(other) != 0 {
		t.Fatalf("pinned chat also appeared in history: %v", other)
	}
	if pins := requireData(t, admin.query(t, historyQuery, nil))["pinned"].([]any); len(pins) != 0 {
		t.Fatalf("other user's pin leaked: %v", pins)
	}
	requireData(t, bob.query(t, `mutation($id:String!){setConversationPinned(id:$id,pinned:false)}`, variables))
	history = requireData(t, bob.query(t, historyQuery, nil))
	if pins, recent := history["pinned"].([]any), history["history"].([]any); len(pins) != 0 || len(recent) != 1 {
		t.Fatalf("unpin did not return chat to history: %v", history)
	}

	// Native Codex goals belong to the conversation. Account administrators
	// have no implicit access to a user's goal, receipts or cancellation.
	goal := domain.Goal{ID: "goal", AgentID: chatID, Status: "active", Objective: "User task"}
	if err := admin.engine.Store.Save("goal", chatID, chatID, goal); err != nil {
		t.Fatal(err)
	}
	for _, field := range []string{"goal", "goalHistory", "goalReviews"} {
		query := `query($id:String!){` + field + `(agentId:$id){__typename}}`
		requireData(t, admin.query(t, query, map[string]any{"id": "private-agent"}))
		requireData(t, bob.query(t, query, variables))
		reject(admin, query, variables)
		reject(&bob, query, map[string]any{"id": "private-agent"})
	}
	const cancel = `mutation($id:String!){cancelGoal(agentId:$id,goalId:"goal")}`
	const inspect = `query($id:String!){conversation(id:$id){goal{id status objective}}}`
	reject(admin, cancel, variables)
	reject(admin, inspect, variables)
	checkGoal := func(status string) {
		data := requireData(t, bob.query(t, inspect, variables))["conversation"].(map[string]any)["goal"].(map[string]any)
		if data["objective"] != goal.Objective || data["status"] != status {
			t.Fatal("unexpected chat goal", data)
		}
	}
	checkGoal("active")
	for _, field := range []string{"stopAgent", "resumeInputs"} {
		reject(&bob, `mutation($id:String!){`+field+`(agentId:$id,goalId:"previous")}`, variables)
		checkGoal("active")
	}
	const pause = `mutation($id:String!){stopAgent(agentId:$id,goalId:"goal")}`
	reject(admin, pause, variables)
	requireData(t, bob.query(t, pause, variables))
	checkGoal("paused")
	requireData(t, bob.query(t, cancel, variables))
	checkGoal("cancelled")
	reject(&bob, `mutation($id:String!){createConversation(workspaceId:$id,name:"Child"){id}}`, variables)

	for _, probe := range []struct {
		client *http.Client
		method string
		want   int
	}{
		{bob.client, http.MethodHead, http.StatusNoContent},
		{bob.client, http.MethodGet, http.StatusUpgradeRequired},
		{admin.client, http.MethodHead, http.StatusNotFound},
		{admin.client, http.MethodGet, http.StatusNotFound},
	} {
		request, err := http.NewRequest(probe.method, admin.server.URL+"/side/"+chatID, nil)
		if err != nil {
			t.Fatal(err)
		}
		request.Header.Set("Origin", admin.server.URL)
		response, err := probe.client.Do(request)
		if err != nil {
			t.Fatal(err)
		}
		response.Body.Close()
		if response.StatusCode != probe.want {
			t.Errorf("%s side endpoint returned %d, want %d", probe.method, response.StatusCode, probe.want)
		}
	}

	const attachment = "private note without a VM"
	path := admin.server.URL + "/attachments/" + chat["id"].(string) + "/chat-file?name=note.txt"
	for _, upload := range []struct {
		client *http.Client
		status int
	}{
		{admin.client, http.StatusNotFound},
		{bob.client, http.StatusOK},
	} {
		response, err := upload.client.Post(path, "text/plain", strings.NewReader(attachment))
		if err != nil {
			t.Fatal(err)
		}
		response.Body.Close()
		if response.StatusCode != upload.status {
			t.Fatalf("upload got HTTP %d; want %d", response.StatusCode, upload.status)
		}
	}

	_, blob, err := admin.engine.Store.Attachment(chat["id"].(string), "chat-file")
	if err != nil || string(blob) != attachment {
		t.Fatalf("attachment was not buffered on the server: %q, %v", blob, err)
	}

	const membership = `mutation($mode:String!){setConversationShare(agentId:"private-agent",username:"bob",permission:$mode,related:true)}`
	requireData(t, admin.query(t, membership, map[string]any{"mode": "editor"}))
	requireData(t, bob.query(t, `{project(id:"private-project"){id}}`, nil))
	checkDirectory(&bob, map[string]string{chatID: "", "private-agent": "private-project"})
	memberAccess := checkSSHAccess(bob.client, sshPath, http.StatusOK)
	if memberAccess["canEdit"] != false || memberAccess["publicKey"] != key {
		t.Fatal("project member did not receive read-only access to the agent's public key")
	}
	response, err := bob.client.Post(sshPath, "application/json", strings.NewReader(`{"action":"compatible"}`))
	if err != nil {
		t.Fatal(err)
	}
	response.Body.Close()
	if response.StatusCode != http.StatusForbidden {
		t.Fatalf("project member could change SSH access: HTTP %d", response.StatusCode)
	}
	question := domain.Question{ID: "codex-question-owner-only", AgentID: "private-agent",
		ApproverUserID: domain.InitialUserID, Title: "Approve a dataset publication?", Status: "open"}
	if err := admin.engine.Store.Save("question", question.ID, question.AgentID, question); err != nil {
		t.Fatal(err)
	}
	const approveDataset = `mutation($id:String!){answerQuestion(id:$id,answer:"Approve",status:"answered")}`
	questionID := map[string]any{"id": question.ID}
	reject(&bob, approveDataset, questionID)
	requireData(t, admin.query(t, approveDataset, questionID))
	reject(&bob, `mutation {archiveProject(projectId:"private-project")}`, nil)
	requireData(t, admin.query(t, membership, map[string]any{"mode": ""}))
	reject(&bob, `{agent(id:"private-agent"){id}}`, nil)
	checkDirectory(&bob, map[string]string{chatID: ""})
}

func seedAccessibleProject(t *testing.T, store *datastore.Instance, projectID string, agentIDs ...string) {
	t.Helper()
	if err := store.Save("project", projectID, "", domain.Project{ID: projectID, Name: projectID}); err != nil {
		t.Fatal(err)
	}
	for _, id := range agentIDs {
		if err := store.Save("agent", id, projectID, domain.Agent{ID: id, ProjectID: projectID, Role: "main"}); err != nil {
			t.Fatal(err)
		}
	}
}

func TestConversationCapabilitiesStayWithOwnerAndRespectGrants(t *testing.T) {
	admin, bob, owner := settingsAccounts(t)
	store := admin.engine.Store
	chat := requireData(t, bob.query(t, `mutation{createConversation{id}}`, nil))["createConversation"].(map[string]any)
	id := chat["id"].(string)
	const choose = `mutation($id:String!,$target:String!){setConversationTarget(id:$id,target:$target)}`
	const repo = `mutation($id:String!,$url:String!){setConversationRepository(id:$id,url:$url)}`
	const read = `query($id:String!){agent(id:$id){executionTarget repositories{url readOnly}}}`
	for _, m := range []domain.Machine{{ID: "mine", OwnerID: owner}, {ID: "other", OwnerID: domain.InitialUserID}, {ID: "shared"}, {ID: "jump", JumpHostOnly: true, OwnerID: owner}} {
		if err := store.Save("machine", m.ID, "", m); err != nil {
			t.Fatal(err)
		}
	}
	pool := domain.Pool{ID: "farm", Machines: []domain.Machine{{ID: "vm"}}}
	if err := store.Save("pool", pool.ID, "", pool); err != nil {
		t.Fatal(err)
	}
	for _, target := range []string{"local", "disabled", "machine:jump", "machine:other", "machine:shared", "pool:farm", "machine:farm/vm"} {
		rejectSettings(t, bob, choose, map[string]any{"id": id, "target": target})
	}
	args := map[string]any{"id": id, "target": "machine:mine"}
	rejectSettings(t, admin, choose, args)
	requireData(t, bob.query(t, choose, args))
	if err := store.SaveTargetGrants(owner, []string{"pool:farm", "machine:shared"}); err != nil {
		t.Fatal(err)
	}
	for _, target := range []string{"machine:shared", "pool:farm"} {
		args["target"] = target
		requireData(t, bob.query(t, choose, args))
	}
	const ssh = "git@example.org:user/repo.git"
	args = map[string]any{"id": id, "url": ssh}
	rejectSettings(t, admin, repo, args)
	for _, bad := range []string{"https://user:token@example.org/x", "https://example.org/repo?secret=abc", "file:///tmp/test"} {
		rejectSettings(t, bob, repo, map[string]any{"id": id, "url": bad})
	}
	for _, url := range []string{ssh, ssh, "https://example.org/project"} {
		args["url"] = url
		requireData(t, bob.query(t, repo, args))
	}
	data := requireData(t, bob.query(t, read, map[string]any{"id": id}))["agent"].(map[string]any)
	if sources := data["repositories"].([]any); data["executionTarget"] != "pool:farm" || len(sources) != 2 || sources[0].(map[string]any)["readOnly"] != true {
		t.Fatal(data)
	}
	rejectSettings(t, admin, read, map[string]any{"id": id})
	if err := store.SaveTargetGrants(owner, nil); err != nil {
		t.Fatal(err)
	}
	rejectSettings(t, bob, choose, map[string]any{"id": id, "target": "pool:farm"})
	requireData(t, bob.query(t, choose, map[string]any{"id": id, "target": ""}))
}

func TestWorkspaceRoutesCheckConversationBeforeProvisioning(t *testing.T) {
	f := newAPIFixture(t)
	requireData(t, f.query(t, `mutation {setup(username:"alice",password:"correct test password",commitIdentity:{name:"Alice",email:"alice@example.org"})}`, nil))
	seedAccessibleProject(t, f.engine.Store, "a", "one")
	seedAccessibleProject(t, f.engine.Store, "b", "two")
	requireData(t, f.query(t, `{editorSession(projectId:"a",agentId:"one"){id}}`, nil))
	for _, query := range []string{
		`{editorSession(projectId:"a",agentId:"two"){id}}`,
		`mutation {startEditor(projectId:"a",agentId:"two"){error}}`,
	} {
		if f.query(t, query, nil)["errors"] == nil {
			t.Fatalf("cross-workspace selection: %s", query)
		}
	}
	for id, want := range map[string]int{"one": 200, "two": 404, "missing": 404, "": 200} {
		req, err := http.NewRequest("POST", f.server.URL+"/terminal/a?agent="+id, nil)
		if err != nil {
			t.Fatal(err)
		}
		req.Header.Set("Origin", f.server.URL)
		resp, err := f.client.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		resp.Body.Close()
		if resp.StatusCode != want {
			t.Fatalf("agent %q probe: %d want %d", id, resp.StatusCode, want)
		}
	}
}

func TestConversationSharesLimitReadersToTheSelectedTranscript(t *testing.T) {
	owner, guest, _ := settingsAccounts(t)
	store := owner.engine.Store
	seedAccessibleProject(t, store, "team", "one")
	const write = `mutation($id:String!,$role:String!,$related:Boolean!){
        setConversationShare(agentId:$id,username:"bob",permission:$role,related:$related)}`
	const list = `{conversationShares(agentId:"one"){username permission partial}}`
	vars := map[string]any{"id": "one", "role": "reader", "related": false}
	requireData(t, owner.query(t, write, vars))
	const read = `{conversation(id:"one"){permission agent{id}}}`
	requireData(t, guest.query(t, read, nil))
	// The guest was the only reader when there was only one conversation.
	// Even in this case later unrelated conversations must stay private.
	if err := store.Save("agent", "two", "team", domain.Agent{ID: "two", ProjectID: "team", Role: "main"}); err != nil {
		t.Fatal(err)
	}
	requireData(t, guest.query(t, read, nil))
	const expanded = `{conversation(id:"one"){
        permission workspace{id} related{id} machineName sandboxMode sandboxStatus{machineId} modelDefaults{main{modelId}}
    }}`
	partial := requireData(t, guest.query(t, expanded, nil))["conversation"].(map[string]any)
	for _, field := range []string{"workspace", "machineName", "sandboxMode", "sandboxStatus", "modelDefaults"} {
		if partial[field] != nil {
			t.Fatalf("individual share disclosed %s", field)
		}
	}
	if partial["permission"] != "reader" || len(partial["related"].([]any)) != 0 {
		t.Fatal(partial)
	}
	full := requireData(t, owner.query(t, expanded, nil))["conversation"].(map[string]any)
	if full["workspace"].(map[string]any)["id"] != "team" || len(full["related"].([]any)) != 2 {
		t.Fatal(full)
	}
	rows := requireData(t, owner.query(t, list, nil))["conversationShares"].([]any)
	if len(rows) != 1 || rows[0].(map[string]any)["partial"] != true {
		t.Fatal(rows)
	}
	const other = `{conversation(id:"two"){agent{id}}}`
	for _, q := range []string{other, list, `{project(id:"team"){id}}`, `{editorSession(projectId:"team",agentId:"one"){id}}`, `mutation{prompt(agentId:"one",text:"test")}`} {
		rejectSettings(t, guest, q, nil)
	}
	rejectSettings(t, guest, write, vars)
	for _, mode := range []string{"owner", "unknown", "editor"} {
		vars["role"] = mode
		rejectSettings(t, owner, write, vars)
	}
	requireData(t, guest.query(t, read, nil))
	rejectSettings(t, guest, other, nil)
	vars["related"] = true
	requireData(t, owner.query(t, write, vars))
	requireData(t, guest.query(t, other, nil))
	vars["related"] = false
	vars["role"] = ""
	requireData(t, owner.query(t, write, vars))
	rejectSettings(t, guest, read, nil)
	requireData(t, guest.query(t, other, nil))
	rejectSettings(t, guest, `mutation{prompt(agentId:"two",text:"test")}`, nil)
	vars["related"] = true
	requireData(t, owner.query(t, write, vars))
	rejectSettings(t, guest, other, nil)
	standalone := requireData(t, owner.query(t, `mutation{createConversation{id}}`, nil))["createConversation"].(map[string]any)
	vars["id"], vars["role"] = standalone["id"], "reader"
	rejectSettings(t, owner, write, vars)
}
