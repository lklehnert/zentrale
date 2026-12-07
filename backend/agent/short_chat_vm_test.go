package agent

import (
	"archive/tar"
	"archive/zip"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestShortChatVMLazyAndOwnerScoped(t *testing.T) {
	var calls atomic.Int32
	var lock sync.Mutex
	var staged []map[string]any
	guestCommand := "# " + strings.Repeat("x", 140<<10) + "\nprintf 'from guest'"

	engine, projectChat, project := vmExecutionTestEngine(t, nil, func(command string, input io.Reader, stdout, stderr io.Writer) int {
		calls.Add(1)
		command = strings.ReplaceAll(command, `'"'"'`, `'`)
		if strings.Contains(command, guestCommand) {
			t.Error("user command appeared in a host command; it belongs only in the guest stdin payload")
			return 1
		}

		switch {
		case strings.Contains(command, "short-chat workspace is not a private directory"):
		case strings.Contains(command, " 'ensure'"):
		case strings.Contains(command, " 'stage'"):
			var payload struct {
				Execution map[string]any `json:"execution"`
			}
			if err := json.NewDecoder(input).Decode(&payload); err != nil {
				t.Error(err)
				return 1
			}

			lock.Lock()
			staged = append(staged, payload.Execution)
			lock.Unlock()
			fmt.Fprint(stdout, "/tmp/test-vm/requests/0123456789abcdef0123456789abcdef")
		case strings.Contains(command, " 'run'"):
			fmt.Fprint(stdout, "from guest")
		default:
			t.Error("unexpected host operation")
			return 1
		}
		return 0
	})

	alice := addTestChatUser(t, engine, "alice-short-chat")
	bob := addTestChatUser(t, engine, "bob-short-chat")
	first := createTestShortChat(t, engine, alice)
	second := createTestShortChat(t, engine, alice)
	third := createTestShortChat(t, engine, bob)
	machineID := project.MachineIDs[0]
	ctx := context.Background()

	cwd, relay, cleanup, err := engine.codexWorkspace(ctx, first)
	if err != nil || cwd != "" || relay != "" || calls.Load() != 0 {
		t.Fatalf("plain short chat prepared a VM: %q %q %d %v", cwd, relay, calls.Load(), err)
	}
	cleanup()

	checkShortChatShareWithoutVM(t, engine, first)
	forged := first
	forged.ChatOwnerID = bob
	for _, tc := range []struct {
		chat            domain.Agent
		machineID, pool string
	}{
		{first, "", ""},
		{first, machineID, "both"},
		{projectChat, machineID, ""},
		{forged, machineID, ""},
	} {
		if _, err := engine.RunShortChatCommand(ctx, tc.chat, tc.machineID, tc.pool, guestCommand); err == nil {
			t.Fatal("invalid short-chat command was accepted")
		}
	}
	if calls.Load() != 0 {
		t.Fatalf("plain chat, share read, or rejected command started remote work: %d calls", calls.Load())
	}
	if _, pinned, err := engine.loadShortChatPlacement(alice, machineID, ""); err != nil || pinned {
		t.Fatalf("plain chat unexpectedly acquired VM placement: pinned=%t err=%v", pinned, err)
	}

	for _, chat := range []domain.Agent{first, second, third} {
		output, err := engine.RunShortChatCommand(ctx, chat, machineID, "", guestCommand)
		if err != nil || !strings.Contains(output, "from guest") {
			t.Fatalf("short-chat command output=%q err=%v", output, err)
		}
	}
	placement, pinned, err := engine.loadShortChatPlacement(alice, machineID, "")
	if err != nil || !pinned || placement.MemberID != machineID {
		t.Fatalf("placement=%+v pinned=%t err=%v", placement, pinned, err)
	}
	remoteBeforeChange := calls.Load()
	if _, err := engine.RunShortChatCommand(ctx, first, "other-machine", "", guestCommand); err == nil || calls.Load() != remoteBeforeChange {
		t.Fatal("changing the target must not silently place an existing user on another machine")
	}

	lock.Lock()
	defer lock.Unlock()
	if len(staged) != 3 {
		t.Fatalf("staged requests: %d", len(staged))
	}
	for i, execution := range staged {
		chat := []domain.Agent{first, second, third}[i]
		scope, ok := execution["projectId"].(string)
		if !ok || !strings.HasPrefix(scope, "shortchat-") || len("project-"+scope) > 80 || scope == project.ID ||
			execution["agentId"] != "project-"+scope || execution["network"] != false || execution["guestRoot"] != false ||
			execution["tooling"] != false || execution["storage"] != nil || execution["workspace"] == project.Directory {
			t.Errorf("unexpected execution payload: %+v", execution)
		}
		guestScript, _ := execution["command"].(string)
		if !strings.Contains(guestScript, "/home/zentrale/project/chat-"+shortChatDigest(scope, chat.ID)) ||
			strings.Contains(guestScript, "from guest") || execution["shortChatScript"] != guestCommand {
			t.Errorf("command uses wrong working directory: %s", guestScript)
		}
	}
	for _, key := range []string{"projectId", "agentId", "workspace", "temporaryDirectory"} {
		if staged[0][key] != staged[1][key] || staged[0][key] == staged[2][key] {
			t.Errorf("short-chat VM isolation mismatch for %q", key)
		}
	}
}

func TestShortChatVenvReviewsDownloadsAndReportsProgress(t *testing.T) {
	var reviews, installs atomic.Int32
	var allow atomic.Bool
	engine, _, project := vmExecutionTestEngine(t, providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		reviews.Add(1)
		if !strings.Contains(JSON(request.Messages), "openpyxl==3.1.5") {
			t.Error("review did not receive the package name")
		}
		if !allow.Load() {
			return providers.Result{Text: `{"allowed":false,"reason":"deny download"}`}, nil
		}
		return providers.Result{Text: `{"allowed":true}`}, nil
	}), func(command string, input io.Reader, stdout, stderr io.Writer) int {
		command = strings.ReplaceAll(command, `'"'"'`, `'`)
		switch {
		case strings.Contains(command, "short-chat workspace is not a private directory"):
		case strings.Contains(command, " 'ensure'"):
		case strings.Contains(command, " 'stage'"):
			installs.Add(1)
			var payload struct {
				Execution map[string]any `json:"execution"`
			}
			if err := json.NewDecoder(input).Decode(&payload); err != nil {
				t.Error(err)
				return 1
			}
			if execution := payload.Execution; execution["network"] != true || execution["startupProgress"] != true ||
				!strings.Contains(stringArg(execution, "shortChatScript"), "uv --no-config pip install") ||
				strings.Contains(stringArg(execution, "command"), "--bind . /home/zentrale/project") {
				t.Errorf("installer was not scoped to approved packages and a fresh directory: %+v", execution)
			}
			fmt.Fprintln(stderr, "ZENTRALE_STARTUP_PHASE vm_starting")
			fmt.Fprintln(stderr, "ZENTRALE_STARTUP_PHASE vm_installing_packages")
			fmt.Fprintln(stdout, "/tmp/test-vm/requests/0123456789abcdef0123456789abcdef")
		case strings.Contains(command, " 'run'"):
			fmt.Fprintln(stdout, "ZENTRALE_STARTUP_PHASE vm_preparing_tools") // Guest output cannot update progress.
			fmt.Fprintln(stdout, "\nZENTRALE_SHORT_CHAT_EXIT 0")
		default:
			t.Error("unexpected host operation")
			return 1
		}
		return 0
	})
	if _, err := engine.SaveShortChatSettings(ShortChatSettings{MachineID: project.MachineIDs[0]}); err != nil {
		t.Fatal(err)
	}
	chat := createTestShortChat(t, engine, addTestChatUser(t, engine, "python-chat"))
	chat = seedLegacyReviewer(t, engine, chat, domain.ModelChoice{})
	call := providers.Call{Name: "venv_create", Arguments: map[string]any{"packages": []any{"https://example.invalid/package.whl"}}}
	if _, err := engine.shortChatTool(t.Context(), chat, call); err == nil || reviews.Load() != 0 || installs.Load() != 0 {
		t.Fatal("invalid package reached the reviewer or VM", err)
	}
	call.Arguments["packages"] = []any{"openpyxl==3.1.5"}
	if _, err := engine.shortChatTool(t.Context(), chat, call); err == nil || reviews.Load() != 1 || installs.Load() != 0 {
		t.Fatal("denied package reached the VM", err)
	}
	allow.Store(true)
	result, err := engine.shortChatTool(t.Context(), chat, call)
	if err != nil || !strings.HasSuffix(stringArg(result.(map[string]any), "python"), "/bin/python") || installs.Load() != 1 {
		t.Fatalf("venv result=%v, error=%v, installs=%d", result, err, installs.Load())
	}
	attention := map[string]bool{}
	events, err := engine.Store.Events(0, 500)
	if err != nil {
		t.Fatal(err)
	}
	for _, event := range events {
		if event.Type != "agent_run" || event.AgentID != chat.ID {
			continue
		}
		var state domain.AgentRunState
		if err := json.Unmarshal([]byte(event.Data), &state); err != nil {
			t.Fatal(err)
		}
		attention[state.Phase] = true
	}
	for _, phase := range []string{"tool_review", "sandbox", "vm_starting", "vm_installing_packages", "installing_python_packages", "tools"} {
		if !attention[phase] {
			t.Errorf("short chat did not publish %q: %v", phase, attention)
		}
	}
	if attention["vm_preparing_tools"] {
		t.Fatal("guest command output changed the startup phase")
	}
}

func TestShortChatCodeStagesShareOriginalsOnlyWithAccessAndApproval(t *testing.T) {
	const filename = "Gifts, cards.xlsx"
	const originalPath = "Templates/" + filename
	const guestPath = "/tmp/attachments/share.1/" + filename
	var workbook bytes.Buffer
	writer := zip.NewWriter(&workbook)
	sheet, err := writer.Create("xl/worksheets/sheet1.xml")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := io.WriteString(sheet, `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cols><col min="1" max="1" width="32" customWidth="1"/></cols><sheetData/></worksheet>`); err != nil {
		t.Fatal(err)
	}
	if err := writer.Close(); err != nil {
		t.Fatal(err)
	}

	var allow atomic.Bool
	var downloads, runs atomic.Int32
	engine, _, project := vmExecutionTestEngine(t, providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		input := JSON(request.Messages)
		if !strings.Contains(input, "shareFiles") || !strings.Contains(input, originalPath) {
			t.Error("review did not receive the selected share path")
		}
		if allow.Load() {
			return providers.Result{Text: `{"allowed":true}`}, nil
		}
		return providers.Result{Text: `{"allowed":false,"reason":"denied for test"}`}, nil
	}), func(command string, input io.Reader, stdout, stderr io.Writer) int {
		command = strings.ReplaceAll(command, `'"'"'`, `'`)
		switch {
		case strings.Contains(command, "short-chat workspace is not a private directory"), strings.Contains(command, " 'ensure'"):
		case strings.Contains(command, " 'stage'"):
			var payload struct {
				Execution struct {
					Command, ShortChatScript string
					Network                  bool
				}
			}
			if err := json.NewDecoder(input).Decode(&payload); err != nil ||
				payload.Execution.Network || !strings.Contains(payload.Execution.Command, "tar -xf - -C /tmp/attachments") ||
				!strings.Contains(payload.Execution.ShortChatScript, guestPath) {
				t.Error("share file was not staged for the reviewed offline command", err)
				return 1
			}
			fmt.Fprint(stdout, "/tmp/test-vm/requests/0123456789abcdef0123456789abcdef")
		case strings.Contains(command, " 'run'"):
			runs.Add(1)
			archive := tar.NewReader(input)
			header, err := archive.Next()
			if err != nil || header.Name != "share.1/"+filename || header.Mode != 0600 || header.Typeflag != tar.TypeReg {
				t.Errorf("unexpected staged file: %+v, %v", header, err)
				return 1
			}
			data, err := io.ReadAll(archive)
			if err != nil || !bytes.Equal(data, workbook.Bytes()) {
				t.Error("the archive did not contain the unchanged binary share file", err)
				return 1
			}
			if _, err := archive.Next(); err != io.EOF {
				t.Error("unexpected extra share file", err)
				return 1
			}
			fmt.Fprint(stdout, "workbook available\nZENTRALE_SHORT_CHAT_EXIT 0\n")
		default:
			t.Error("unexpected host operation")
			return 1
		}
		return 0
	})
	if _, err := engine.SaveShortChatSettings(ShortChatSettings{MachineID: project.MachineIDs[0]}); err != nil {
		t.Fatal(err)
	}

	owner := addTestChatUser(t, engine, "template-owner")
	chat := createTestShortChat(t, engine, owner)
	chat = seedLegacyReviewer(t, engine, chat, domain.ModelChoice{})
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		root := "/template-owner"
		directory := r.URL.Path == root+"/" || r.URL.Path == root+"/Templates/"
		original := r.URL.Path == root+"/"+originalPath
		if r.Method == "PROPFIND" && (directory || original) {
			kind := ""
			if directory {
				kind = "<d:collection/>"
			}
			w.WriteHeader(http.StatusMultiStatus)
			fmt.Fprintf(w, `<d:multistatus xmlns:d="DAV:"><d:response><d:href>%s</d:href><d:propstat><d:prop><d:resourcetype>%s</d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>`, r.URL.EscapedPath(), kind)
			return
		}
		if r.Method == "GET" && original {
			downloads.Add(1)
			w.Write(workbook.Bytes())
			return
		}
		http.NotFound(w, r)
	}))
	defer server.Close()
	config, err := engine.SaveFileShare(FileShareConfig{Protocol: "webdav", Endpoint: server.URL, Root: "{username}", Name: "Templates"}, nil)
	if err != nil {
		t.Fatal(err)
	}
	call := providers.Call{Name: "run_code", Arguments: map[string]any{
		"command": "test -r '" + guestPath + "'", "justification": "Read the requested template",
		"shareFiles": []any{map[string]any{"shareId": config.ID, "path": originalPath}},
	}}
	if _, err := engine.shortChatTool(t.Context(), chat, call); err == nil || downloads.Load() != 0 || runs.Load() != 0 {
		t.Fatal("denied command reached the share or sandbox", err)
	}
	allow.Store(true)
	if result, err := engine.shortChatTool(t.Context(), chat, call); err != nil || !strings.Contains(fmt.Sprint(result), "workbook available") || downloads.Load() != 1 || runs.Load() != 1 {
		t.Fatalf("share-backed execution: result=%v, error=%v, downloads=%d, runs=%d", result, err, downloads.Load(), runs.Load())
	}
	config.ExcludedUserIDs = []string{owner}
	if _, err := engine.SaveFileShare(config, nil); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.shortChatTool(t.Context(), chat, call); !errors.Is(err, errChatShareUnavailable) || downloads.Load() != 1 || runs.Load() != 1 {
		t.Fatal("revoked share reached the server or sandbox", err)
	}
}

func addTestChatUser(t *testing.T, engine *Engine, name string) string {
	t.Helper()
	user := domain.User{ID: NewID(), Username: name, Name: name, Role: domain.RoleUser}
	if err := engine.Store.InsertAccount(datastore.Account{User: user, PasswordHash: "test-only-hash"}); err != nil {
		t.Fatal(err)
	}
	return user.ID
}

func createTestShortChat(t *testing.T, engine *Engine, ownerID string) domain.Agent {
	t.Helper()
	chat, err := engine.CreateShortChat(ownerID, "Test short chat")
	if err != nil {
		t.Fatal(err)
	}
	return chat
}

func checkShortChatShareWithoutVM(t *testing.T, engine *Engine, chat domain.Agent) {
	t.Helper()
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == "PROPFIND":
			w.WriteHeader(http.StatusMultiStatus)
			kind := ""
			if r.URL.Path == "/" {
				kind = "<d:collection/>"
			}
			fmt.Fprintf(w, `<d:multistatus xmlns:d="DAV:"><d:response><d:href>%s</d:href><d:propstat><d:prop><d:resourcetype>%s</d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>`, r.URL.Path, kind)
		case r.Method == "GET" && r.URL.Path == "/note.txt":
			fmt.Fprint(w, "share-only data")
		default:
			http.NotFound(w, r)
		}
	}))
	defer server.Close()

	share, err := engine.SaveFileShare(FileShareConfig{Protocol: "webdav", Endpoint: server.URL, Root: "/", Name: "Test"}, nil)
	if err != nil {
		t.Fatal(err)
	}
	got, err := engine.shortChatTool(context.Background(), chat, providers.Call{
		Name: "share_read", Arguments: map[string]any{"shareId": share.ID, "path": "note.txt"},
	})
	if err != nil || got != (shareExcerpt{Text: "share-only data"}) {
		t.Fatalf("share read without a VM: got=%v err=%v", got, err)
	}

	got, err = engine.shortChatTool(t.Context(), chat, providers.Call{
		Name: "share_read", Arguments: map[string]any{"shareId": share.ID, "path": "note.txt", "offset": 6, "limit": 4},
	})
	excerpt, ok := got.(shareExcerpt)
	if err != nil || !ok || excerpt.Text != "only" || excerpt.Offset != 6 || excerpt.NextOffset == nil || *excerpt.NextOffset != 10 {
		t.Fatalf("share excerpt without a VM: got=%+v err=%v", got, err)
	}
}
