package datastore

import (
	"database/sql"
	"errors"
	"fmt"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func TestShortChatsListByLastChangeBeforePaging(t *testing.T) {
	store, err := Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	base := time.Now().UTC().Add(-24 * time.Hour)
	for _, row := range []struct {
		kind, id, parent string
		minute           int
		data             map[string]any
	}{
		{"agent", "renamed", "", 0, map[string]any{"role": "main", "chatOwnerId": "owner"}},
		{"agent", "updated", "", 1, map[string]any{"role": "main", "chatOwnerId": "owner"}},
		{"agent", "queued", "", 2, map[string]any{"role": "main", "chatOwnerId": "owner"}},
		{"agent", "new", "", 3, map[string]any{"role": "main", "chatOwnerId": "owner"}},
		{"message", "reply", "updated", 4, map[string]any{"role": "assistant"}},
		{"agent_input", "instruction", "queued", 5, map[string]any{"status": "queued"}},
		{"agent", "pinned", "", 6, map[string]any{"role": "main", "chatOwnerId": "owner", "chatPinned": true}},
		{"agent", "private", "", 7, map[string]any{"role": "main", "chatOwnerId": "someone-else"}},
	} {
		row.data["id"] = row.id
		if err := store.Save(row.kind, row.id, row.parent, row.data); err != nil {
			t.Fatal(err)
		}
		at := base.Add(time.Duration(row.minute) * time.Minute).Format(resourceTimeLayout)
		if _, err := store.db.Exec("UPDATE "+tableFor(row.kind)+" SET created_at=? WHERE kind=? AND id=?", at, row.kind, row.id); err != nil {
			t.Fatal(err)
		}
	}
	if err := store.PatchShortChat("renamed", map[string]any{"name": "New title"}); err != nil {
		t.Fatal(err)
	}
	for _, page := range []struct {
		pinned bool
		offset int
		ids    []string
	}{
		{false, 0, []string{"renamed", "queued"}},
		{false, 2, []string{"updated", "new"}},
		{true, 0, []string{"pinned"}},
	} {
		rows, err := store.UserConversations("owner", "", 2, page.offset, []string{"id"}, &page.pinned)
		if err != nil {
			t.Fatal(err)
		}
		var ids []string
		for _, row := range rows {
			ids = append(ids, row["id"].(string))
		}
		if !slices.Equal(ids, page.ids) {
			t.Fatalf("pinned=%t offset=%d: got %v, want %v", page.pinned, page.offset, ids, page.ids)
		}
	}
}

func TestConversationExpiryHonorsStoredPrecision(t *testing.T) {
	store, err := Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	cutoff := time.Date(2026, 1, 1, 0, 0, 0, 123456789, time.UTC)
	for i, id := range []string{"before", "at", "after"} {
		if err := store.Save("agent", id, "", domain.Agent{ID: id, Role: "main", ChatOwnerID: "owner"}); err != nil {
			t.Fatal(err)
		}
		when := cutoff.Add(time.Duration(i-1) * time.Nanosecond)
		if _, err := store.db.Exec("UPDATE conversations SET created_at=? WHERE kind='agent' AND id=?", when.Format(resourceTimeLayout), id); err != nil {
			t.Fatal(err)
		}
	}
	rows, err := store.ExpiredShortChats(cutoff, cutoff, "", 100)
	if err != nil || len(rows) != 2 || rows[0]["id"] != "at" || rows[1]["id"] != "before" {
		t.Fatalf("expiry at nanosecond boundary: %v, %v", rows, err)
	}
}

func TestRemoveProjectCascadesAndPreservesOtherResources(t *testing.T) {
	store, err := Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	for _, item := range []struct {
		kind, id, parent string
		value            any
	}{
		{"project", "project", "", map[string]any{"id": "project"}},
		{"agent", "main", "project", map[string]any{"projectId": "project"}},
		{"agent", "child", "project", map[string]any{"projectId": "project", "parentId": "main"}},
		{"agent", "approver", "project", map[string]any{"projectId": "project", "role": "approver"}},
		{"message", "message", "child", map[string]any{"agentId": "child"}},
		{"plan", "plan", "main", map[string]any{"steps": []string{"work"}}},
		{"source", "source", "project", map[string]any{"projectId": "project"}},
		{"microvm", "vm", "editor-scope", map[string]any{"projectId": "project"}},
		{"project_storage", "storage", "project", map[string]any{}},
		{"project_workspace", "workspace", "project", map[string]any{}},
		{"project", "other", "", map[string]any{"id": "other"}},
		{"agent", "other-agent", "other", map[string]any{"projectId": "other"}},
		{"source", "other-source", "other", map[string]any{"projectId": "other"}},
		{"provider", "shared-provider", "", map[string]any{}},
		{"machine", "shared-machine", "", map[string]any{}},
	} {
		if err := store.Save(item.kind, item.id, item.parent, item.value); err != nil {
			t.Fatal(err)
		}
	}
	for _, id := range []string{"main", "child", "approver", "other-agent"} {
		if _, err := store.AppendEvent("test", id, "{}"); err != nil {
			t.Fatal(err)
		}
	}
	if err := store.RemoveProject(""); err == nil {
		t.Fatal("empty project ID accepted")
	}
	if err := store.RemoveProject("project"); err != nil {
		t.Fatal(err)
	}
	rows, err := store.db.Query(allDocuments())
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	count := 0
	for rows.Next() {
		var kind, id string
		if err := rows.Scan(&kind, &id); err != nil {
			t.Fatal(err)
		}
		if kind == "vm_cleanup" && id == "vm" {
			continue
		} // Durable remote cleanup outlives logical deletion.
		if id != "other" && id != "other-agent" && id != "other-source" && id != "shared-provider" && id != "shared-machine" {
			t.Fatal("orphaned resource", kind, id)
		}
		count++
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	if count != 5 {
		t.Fatal("shared or other-project records removed", count)
	}
	if err := rows.Close(); err != nil {
		t.Fatal(err)
	}
	events, err := store.Events(0, 100)
	if err != nil || len(events) != 1 || events[0].AgentID != "other-agent" {
		t.Fatal("orphaned events", events, err)
	}
}

func TestProjectDeletionResumesAfterInterruptedBatch(t *testing.T) {
	path := filepath.Join(t.TempDir(), "projects.sqlite")
	store, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = store.Close() })
	if err := store.Save("project", "project", "", map[string]any{}); err != nil {
		t.Fatal(err)
	}
	if err := store.Save("agent", "agent", "", map[string]any{"projectId": "project"}); err != nil {
		t.Fatal(err)
	}
	for n := range deletionRows + 1 {
		if _, err := store.AppendEvent("message", "agent", fmt.Sprint(n)); err != nil {
			t.Fatal(err)
		}
	}
	// Stop the second batch after the first one already committed.
	if _, err := store.db.Exec(`CREATE TRIGGER interrupt_deletion BEFORE DELETE ON events
		WHEN old.id>` + fmt.Sprint(deletionRows) + ` BEGIN SELECT RAISE(ABORT, 'interrupted cleanup'); END`); err != nil {
		t.Fatal(err)
	}
	if err := store.BeginProjectDeletion("project"); err != nil {
		t.Fatal(err)
	}
	for _, kind := range []string{"project", "agent"} {
		var value map[string]any
		if err := store.Load(kind, kind, &value); !errors.Is(err, sql.ErrNoRows) {
			t.Fatal("deleted scope is still visible", kind, err)
		}
	}
	if err := store.PurgeDeletedProject(t.Context(), "project"); err == nil {
		t.Fatal("expected interrupted cleanup")
	}
	events, err := store.Events(0, deletionRows+1)
	if err != nil || len(events) != 1 {
		t.Fatal("first batch did not commit", len(events), err)
	}
	if _, err := store.AppendEvent("message", "other-agent", "{}"); err != nil {
		t.Fatal("unrelated write failed", err)
	}
	if err := store.Close(); err != nil {
		t.Fatal(err)
	}
	store, err = Open(path)
	if err != nil {
		t.Fatal(err)
	}
	ids, err := store.PendingProjectDeletions(t.Context())
	if err != nil || len(ids) != 1 || ids[0] != "project" {
		t.Fatal("missing deletion after restart", ids, err)
	}
	if _, err := store.db.Exec("DROP TRIGGER interrupt_deletion"); err != nil {
		t.Fatal(err)
	}
	if err := store.PurgeDeletedProject(t.Context(), "project"); err != nil {
		t.Fatal(err)
	}
	events, err = store.Events(0, 10)
	if err != nil || len(events) != 1 || events[0].AgentID != "other-agent" {
		t.Fatal("remaining events", events, err)
	}
	if pending, err := store.ProjectDeletionPending(t.Context(), "project"); err != nil || pending {
		t.Fatal("deletion did not finish", pending, err)
	}
}

func TestAmbiguousConversationOwnershipFailsClosed(t *testing.T) {
	store, err := Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	if err := store.Save("project", "g", "", domain.Project{ID: "g", OwnerID: "u"}); err != nil {
		t.Fatal(err)
	}
	for _, a := range []domain.Agent{
		{ID: "claimed", Role: "main", ChatOwnerID: "u", ProjectID: "g"},
		{ID: "wrong-parent", Role: "main", ProjectID: "g"},
		{ID: "nested", Role: "main", ChatOwnerID: "u", ParentID: "x"},
		{ID: "different-id", Role: "main", ChatOwnerID: "u"},
	} {
		id, parent := a.ID, ""
		if id == "claimed" {
			parent = "g"
		}
		if id == "different-id" {
			id = "original"
		}
		if err := store.Save("agent", id, parent, a); err != nil {
			t.Fatal(err)
		}
		if _, _, err := store.ConversationHeader("u", id, ""); !errors.Is(err, sql.ErrNoRows) {
			t.Fatal(id, err)
		}
		if _, err := store.AgentSSHKey(id, false, true); !errors.Is(err, sql.ErrNoRows) {
			t.Fatal("SSH identity for invalid chat", id, err)
		}
	}
	for _, sidebar := range []bool{false, true} {
		if rows, err := store.ConversationDirectory("u", sidebar); err != nil || len(rows) != 0 {
			t.Fatal("directory exposed invalid chat", rows, err)
		}
	}
	if rows, err := store.UserConversations("u", "", 50, 0, nil, nil); err != nil || len(rows) != 0 {
		t.Fatal("legacy listing exposed invalid chat", rows, err)
	}
}

func TestSidebarSeeksOnlyMainConversations(t *testing.T) {
	store, err := Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	rows, err := store.db.Query("EXPLAIN QUERY PLAN "+layout.Conversation.Sidebar, "u")
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var plan []string
	for rows.Next() {
		var id, parent, unused int
		var detail string
		if err := rows.Scan(&id, &parent, &unused, &detail); err != nil {
			t.Fatal(err)
		}
		if strings.Contains(detail, "conversation_main") {
			return
		}
		plan = append(plan, detail)
	}
	t.Fatal("sidebar would read every delegated agent", plan, rows.Err())
}
func TestConversationGrantsUpgradeAndRevocation(t *testing.T) {
	path := filepath.Join(t.TempDir(), "before.sqlite")
	store, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	// A previous development installation has the workspace after its chat.
	for _, id := range []string{"a", "b"} {
		if err := store.Save("agent", id, "group", domain.Agent{ID: id, ProjectID: "group", Role: "main"}); err != nil {
			t.Fatal(err)
		}
	}
	group := map[string]any{"id": "group", "ownerId": "owner", "memberIds": []string{"reader", "editor", "reader"}, "readOnlyMemberIds": []string{"reader"}}
	if err := store.Save("project", "group", "", group); err != nil {
		t.Fatal(err)
	}
	want := func(id, user, permission string, write bool) {
		t.Helper()
		_, access, err := store.ConversationHeader(user, id, "")
		if permission == "" {
			if !errors.Is(err, sql.ErrNoRows) {
				t.Fatalf("unexpected access for %s on %s: %v %v", user, id, access, err)
			}
		} else if err != nil || access.Permission != permission || access.CanWrite() != write {
			t.Fatalf("access for %s on %s: %v %v", user, id, access, err)
		}
	}
	want("a", "reader", "", false) // Raw JSON grants nothing on a current database.
	if _, err := store.db.Exec(previousAccounts + "DROP TABLE conversation_grants; PRAGMA user_version=2"); err != nil {
		t.Fatal(err)
	}
	store.Close()
	store, err = Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	for _, id := range []string{"a", "b"} {
		want(id, "owner", "owner", true)
		want(id, "editor", "editor", true)
		want(id, "reader", "reader", false)
		want(id, domain.InitialUserID, "", false)
	}
	if err := store.ShareConversation("a", "owner", "editor", "reader", true); err != nil {
		t.Fatal(err)
	}
	if err := store.ShareConversation("a", "owner", "reader", "", true); err != nil {
		t.Fatal(err)
	}
	// A stale client saving a complete document cannot reinstate old grants.
	if err := store.Save("project", "group", "", group); err != nil {
		t.Fatal(err)
	}
	want("a", "editor", "reader", false)
	want("b", "reader", "", false)
	if rows, err := store.ConversationDirectory("reader", false); err != nil || len(rows) != 0 {
		t.Fatal(rows, err)
	}
	if err := store.Patch("project", "group", map[string]any{"ownerId": "editor"}); err != nil {
		t.Fatal(err)
	}
	want("a", "owner", "", false)
	want("a", "editor", "owner", true)
	if err := store.Patch("project", "group", map[string]any{"ownerId": "owner"}); err != nil {
		t.Fatal(err)
	}
	// Relinquishing ownership does not restore an older reader role.
	want("b", "editor", "", false)
	if err := store.Patch("project", "group", map[string]any{"archived": true}); err != nil {
		t.Fatal(err)
	}
	want("a", "owner", "owner", false)
	if err := store.Save("agent", "a", "", domain.Agent{ID: "a", ChatOwnerID: "solo", Role: "main"}); err != nil {
		t.Fatal(err)
	}
	want("a", "solo", "owner", true)
	want("a", "editor", "", false)
	want("a", "owner", "", false)
	if _, err := store.db.Exec("DELETE FROM shared_workspaces WHERE kind='project' AND id='group'"); err != nil {
		t.Fatal(err)
	}
	var count int
	if err := store.db.QueryRow("SELECT count(*) FROM conversation_grants WHERE conversation_id='b'").Scan(&count); err != nil || count != 0 {
		t.Fatal(count, err)
	}
	want("b", "owner", "", false)
	want("a", "solo", "owner", true)
	if err := store.Patch("agent", "a", map[string]any{"chatOwnerId": "new"}); err != nil {
		t.Fatal(err)
	}
	want("a", "solo", "", false)
	want("a", "new", "owner", true)
	if _, err := store.db.Exec("DELETE FROM conversation_grants WHERE conversation_id='a'"); err != nil {
		t.Fatal(err)
	}
	want("a", "new", "", false)
	if _, err := store.OwnedChat("new", "a"); !errors.Is(err, sql.ErrNoRows) {
		t.Fatal("owner bypassed revocation", err)
	}
	if rows, err := store.ConversationBranches(t.Context(), "new", "a"); err != nil || len(rows) != 0 {
		t.Fatal(rows, err)
	}
	if rows, err := store.UserConversations("new", "", 50, 0, nil, nil); err != nil || len(rows) != 0 {
		t.Fatal(rows, err)
	}
	if rows, err := store.ConversationDirectory("new", false); err != nil || len(rows) != 0 {
		t.Fatal(rows, err)
	}
}

func TestExportRejectsMissingGrantsAndCycles(t *testing.T) {
	store, err := Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	if err := store.Save("project", "group", "", domain.Project{ID: "group", OwnerID: "u"}); err != nil {
		t.Fatal(err)
	}
	root := domain.Agent{ID: "a", ProjectID: "group", ParentID: "c", Role: "main"}
	for _, v := range []domain.Agent{root, {ID: "b", ProjectID: "group", ParentID: "a", Role: "child"}, {ID: "c", ProjectID: "group", ParentID: "b", Role: "child"}} {
		if err := store.Save("agent", v.ID, "group", v); err != nil {
			t.Fatal(err)
		}
	}
	check := func(expected int) {
		t.Helper()
		rows, err := store.ExportThreads(t.Context(), "u", root)
		if err != nil || len(rows) != expected {
			t.Fatalf("export returned %d threads, want %d: %v", len(rows), expected, err)
		}
	}
	check(3)
	for _, id := range []string{"b", "a"} {
		if _, err := store.db.Exec("DELETE FROM conversation_grants WHERE conversation_id=?", id); err != nil {
			t.Fatal(err)
		}
		if id == "b" {
			check(1)
		} else {
			check(0)
		}
	}
}

func TestGrantUpgradePreservesIndividualRevocation(t *testing.T) {
	path := filepath.Join(t.TempDir(), "v5.sqlite")
	store, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := store.db.Exec(`
        INSERT INTO shared_workspaces(kind,id,data) VALUES ('project','w','{"ownerId":"owner","memberIds":["viewer"],"readOnlyMemberIds":["viewer"]}');
        INSERT INTO conversations(kind,id,parent_id,data) VALUES
          ('agent','a','w','{"id":"a","projectId":"w"}'),('agent','b','w','{"id":"b","projectId":"w"}');
        INSERT INTO conversation_grants VALUES ('b','viewer','reader');
        ` + previousAccounts + `PRAGMA user_version=5;`); err != nil {
		t.Fatal(err)
	}
	store.Close()
	for attempt := 0; attempt < 2; attempt++ {
		store, err = Open(path)
		if err != nil {
			t.Fatal(err)
		}
		if _, _, err := store.ConversationHeader("viewer", "a", ""); !errors.Is(err, sql.ErrNoRows) {
			t.Fatal("missing individual grant was restored", err)
		}
		if _, access, err := store.ConversationHeader("viewer", "b", ""); err != nil || access.Permission != "reader" {
			t.Fatal(access, err)
		}
		if _, err := store.db.Exec(`UPDATE shared_workspaces SET data=json_set(data,'$.name','updated') WHERE id='w'`); err != nil {
			t.Fatal(err)
		}
		store.Close()
	}
}

func TestInsertConversationChecksTheLiveGrantsAtPublication(t *testing.T) {
	store, err := Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	if _, err := store.BootstrapAccount(Account{User: domain.User{ID: domain.InitialUserID, Username: "admin", Role: "admin"}, PasswordHash: "fixture"}, ""); err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"owner", "editor", "outside"} {
		if err := store.SaveAccount(domain.InitialUserID, Account{User: domain.User{ID: id, Username: id, Role: "user"}, PasswordHash: "fixture"}, true); err != nil {
			t.Fatal(err)
		}
	}
	save := func(kind, id string, item any) {
		t.Helper()
		if err := store.Save(kind, id, "", item); err != nil {
			t.Fatal(err)
		}
	}
	p := domain.Project{ID: "disk", OwnerID: "owner"}
	save("project", p.ID, p)
	save("provider", "personal", domain.Provider{ID: "personal", OwnerID: p.OwnerID})
	chat := domain.Agent{ProjectID: p.ID, ID: "first", Role: "main", Status: "idle", ProviderID: "personal", ModelID: "enabled"}
	insert := func(who string, ok bool) {
		t.Helper()
		err := store.InsertConversation(who, "owner", chat)
		if (err == nil) != ok || (!ok && !errors.Is(err, sql.ErrNoRows)) {
			t.Fatalf("insert %q as %q: %v, want success=%v", chat.ID, who, err, ok)
		}
	}
	insert("owner", true)
	if err := store.InsertConversation("owner", "owner", chat); err == nil {
		t.Fatal("overwrote a conversation")
	}
	share := func(permission string) {
		t.Helper()
		if err := store.ShareConversation("first", "owner", "editor", permission, true); err != nil {
			t.Fatal(err)
		}
	}
	chat.ID = "next"
	share("editor")
	insert("outside", false)
	chat.ModelID = "unshared"
	insert("editor", false)
	chat.ModelID = "enabled"
	share("reader")
	insert("editor", false)
	share("editor")
	insert("editor", true)
	chat.ID = "third"
	share("")
	insert("editor", false)
	p.Archived = true
	save("project", p.ID, p)
	insert("owner", false)
	p.Archived, p.OwnerID = false, "outside"
	save("project", p.ID, p)
	insert("outside", false) // stale original owner, even for the new owner
	chat.ProjectID, chat.ChatOwnerID = "", "owner"
	insert("outside", false)
	insert("owner", true)
	chat.ID = "fourth"
	if _, err := store.db.Exec("UPDATE users SET disabled=1 WHERE id='owner'"); err != nil {
		t.Fatal(err)
	}
	insert("owner", false)
}

func TestSharedEnvironmentRequiresAllConversationGrants(t *testing.T) {
	store, err := Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	if err := store.Save("project", "g", "", domain.Project{ID: "g", OwnerID: "u"}); err != nil {
		t.Fatal(err)
	}
	if err := store.ShareConversation("a", "u", "member", "editor", true); err == nil {
		t.Fatal("granted access without a chat")
	}
	for _, id := range []string{"a", "b", "c"} {
		if err := store.Save("agent", id, "g", domain.Agent{ID: id, ProjectID: "g", Role: "main"}); err != nil {
			t.Fatal(err)
		}
	}
	if err := store.ShareConversation("a", "u", "member", "editor", true); err != nil {
		t.Fatal(err)
	}
	check := func(user, agent string, want bool) {
		t.Helper()
		access, err := store.EnvironmentAccess(user, "g", agent)
		if (err == nil && access.CanWrite()) != want {
			t.Fatalf("%q %q: %+v %v", user, agent, access, err)
		}
	}
	check("member", "a", true)
	check("member", "", true)
	check("member", "outside", false)
	check("other", "a", false)
	for _, q := range []string{
		"UPDATE conversation_grants SET permission='reader' WHERE conversation_id='a' AND user_id='member'",
		"DELETE FROM conversation_grants WHERE conversation_id='a' AND user_id='member'",
	} {
		if _, err := store.db.Exec(q); err != nil {
			t.Fatal(err)
		}
		check("member", "a", false)
		check("member", "b", false)
		check("member", "", false)
		check("u", "a", true)
		if _, access, err := store.AgentAccess("member", "b", false); err != nil || !access.CanWrite() {
			t.Fatal("lost individual grant", access, err)
		}
		if _, access, err := store.ConversationHeader("member", "b", "g"); err != nil || access.Permission != "reader" || access.CanWrite() {
			t.Fatal("composer offers shell access despite missing shared rights", access, err)
		}
	}
	agent, _, err := store.ConversationHeader("member", "", "g")
	if err != nil || agent.ID != "b" {
		t.Fatal(agent, err)
	}
	for offset, want := range []string{"b", "c"} {
		before := store.ReadQueryCount()
		page, err := store.UserConversations("member", "g", 1, offset, []string{"id"}, nil)
		if err != nil || len(page) != 1 || page[0]["id"] != want || store.ReadQueryCount()-before != 1 {
			t.Fatal(page, err)
		}
	}
}

func TestWorkspaceRightsFollowChatGrantsAcrossUpgrade(t *testing.T) {
	path := filepath.Join(t.TempDir(), "v6.sqlite")
	store, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { store.Close() }()
	if _, err := store.db.Exec(`
        INSERT INTO shared_workspaces(kind,id,data) VALUES ('project','team','{"id":"team","ownerId":"owner"}');
        ` + previousRecipients + `
        INSERT INTO conversation_recipients VALUES ('team','u','editor');
        INSERT INTO conversations(kind,id,parent_id,data) VALUES
          ('agent','a','team','{"id":"a","projectId":"team","role":"main"}'),
          ('agent','b','team','{"id":"b","projectId":"team","role":"main"}');
        INSERT INTO conversation_grants VALUES ('a','u','reader'),('b','u','editor');
        ` + previousAccounts + `PRAGMA user_version=6;`); err != nil {
		t.Fatal(err)
	}
	open := func() {
		t.Helper()
		store.Close()
		reopened, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		store = reopened
	}
	check := func(want string) {
		t.Helper()
		start := store.ReadQueryCount()
		group, access, err := store.AgentAccess("u", "b", true)
		if group != "team" || access.Permission != want || (want == "" && !errors.Is(err, sql.ErrNoRows)) || (want != "" && err != nil) || store.ReadQueryCount()-start != 1 {
			t.Fatal("wrong file access", group, access, err)
		}
		_, access, _, err = store.WorkspaceForUser("u", "team", false)
		if access.Permission != want || (err == nil) != (want != "") {
			t.Fatal("wrong metadata access", access, err)
		}
		rows, err := store.UserProjects("u", 10, 0, []string{"id"})
		if err != nil || (len(rows) > 0) != (want != "") || len(rows) > 0 && rows[0]["permission"] != want {
			t.Fatal("wrong listing", rows, err)
		}
		if _, access, err = store.AgentAccess("u", "b", false); err != nil || access.Permission != "editor" {
			t.Fatal("lost access to transcript", access, err)
		}
		if _, access, err = store.AgentAccess("u", "a", false); access.Permission != want || (err == nil) != (want != "") {
			t.Fatal("wrong individual permission", access, err)
		}
	}
	open()
	check("reader")
	if _, err := store.db.Exec("DELETE FROM conversation_grants WHERE conversation_id='a' AND user_id='u'"); err != nil {
		t.Fatal(err)
	}
	check("")
	if err := store.Patch("project", "team", map[string]any{"ownerId": "next", "name": "renamed"}); err != nil {
		t.Fatal(err)
	}
	check("")
	open()
	check("")
	if group, access, err := store.AgentAccess("next", "b", true); err != nil || group != "team" || access.Permission != "owner" {
		t.Fatal(access, err)
	}
	if _, _, err := store.AgentAccess("owner", "b", true); !errors.Is(err, sql.ErrNoRows) {
		t.Fatal("old owner still has access", err)
	}
	// No original invitation is needed for an actual grant to count.
	if _, err := store.db.Exec("INSERT INTO conversation_grants VALUES ('a','direct','reader'),('b','direct','editor')"); err != nil {
		t.Fatal(err)
	}
	if _, access, err := store.AgentAccess("direct", "b", true); err != nil || access.Permission != "reader" {
		t.Fatal("wrong common permission", access, err)
	}
}

func TestInheritedGrantsIgnoreRetiredInvitations(t *testing.T) {
	path := filepath.Join(t.TempDir(), "v7.sqlite")
	store, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { store.Close() }()
	if _, err = store.db.Exec(`
        INSERT INTO users(id,username,name,role,password_hash) VALUES ('u','user','User','user','hash');
        INSERT INTO shared_workspaces(kind,id,data) VALUES ('project','team','{"id":"team","ownerId":"owner"}');
        INSERT INTO conversations(kind,id,parent_id,data) VALUES
          ('agent','one','team','{"id":"one","projectId":"team"}'),
          ('agent','two','team','{"id":"two","projectId":"team"}');
        INSERT INTO conversation_grants VALUES ('one','u','reader'),('two','u','editor'),('two','partial','editor');
        ` + previousRecipients + `
        INSERT INTO conversation_recipients VALUES ('team','u','editor'),('team','partial','editor'),('team','former','editor');
        ` + previousAccounts + `PRAGMA user_version=7;`); err != nil {
		t.Fatal(err)
	}
	store.Close()
	store, err = Open(path)
	if err != nil {
		t.Fatal(err)
	}
	want := func(id, user, permission string) {
		t.Helper()
		_, access, err := store.AgentAccess(user, id, false)
		if access.Permission != permission || (permission == "" && !errors.Is(err, sql.ErrNoRows)) || (permission != "" && err != nil) {
			t.Fatal(id, user, permission, access, err)
		}
	}
	add := func(id string) {
		t.Helper()
		if err := store.Save("agent", id, "team", domain.Agent{ID: id, ProjectID: "team", Role: "main"}); err != nil {
			t.Fatal(err)
		}
	}
	var n int
	if err = store.db.QueryRow("SELECT json_array_length(value) FROM imported_settings WHERE name='historical-recipients'").Scan(&n); err != nil || n != 3 {
		t.Fatal(n, err)
	}
	if err = store.db.QueryRow("SELECT count(*) FROM sqlite_schema WHERE name='conversation_recipients'").Scan(&n); err != nil || n != 0 {
		t.Fatal(n, err)
	}
	add("three")
	want("three", "u", "")
	want("three", "partial", "")
	want("three", "former", "")
	want("two", "partial", "editor")
	want("two", "u", "editor")
	rows, err := store.Recipients("one", "owner")
	if err != nil || len(rows) != 1 || rows[0]["partial"] != true {
		t.Fatal(rows, err)
	}
	if err = store.ShareConversation("one", "owner", "partial", "", true); err != nil {
		t.Fatal(err)
	}
	want("two", "partial", "")
	if err = store.ShareConversation("one", "owner", "u", "editor", true); err != nil {
		t.Fatal(err)
	}
	want("one", "u", "editor")
	want("three", "u", "editor")
	rows, err = store.Recipients("one", "owner")
	if err != nil || len(rows) != 1 || rows[0]["partial"] != false {
		t.Fatal(rows, err)
	}
	if _, err = store.db.Exec("DELETE FROM conversations WHERE parent_id='team'"); err != nil {
		t.Fatal(err)
	}
	add("again")
	want("again", "u", "")
	want("again", "partial", "")
	want("again", "former", "")
	if err = store.ShareConversation("again", "owner", "u", "reader", true); err != nil {
		t.Fatal(err)
	}
	if _, err = store.db.Exec("UPDATE conversations SET kind='agent_deletion' WHERE id='again'"); err != nil {
		t.Fatal(err)
	}
	add("after")
	want("after", "u", "")
	want("after", "owner", "owner")
}

func TestNoProjectRightsSurviveMigration(t *testing.T) {
	path := filepath.Join(t.TempDir(), "v9.sqlite")
	store, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	_, err = store.db.Exec(previousPolicies + previousRecipients + `
        INSERT INTO imported_settings VALUES ('historical-recipients','[["live","revoked","editor"]]');
        INSERT INTO shared_workspaces(kind,id,data) VALUES
          ('project','empty','{"id":"empty","ownerId":"owner"}'),
          ('project','live','{"id":"live","ownerId":"owner"}');
        INSERT INTO conversations(kind,id,parent_id,data)
          VALUES ('agent','a','live','{"id":"a","projectId":"live","role":"main"}');
        INSERT INTO conversation_grants VALUES ('a','reader','reader');
        INSERT INTO conversation_recipients VALUES ('live','owner','editor'),('empty','old','editor');
        PRAGMA user_version=9;`)
	store.Close()
	if err != nil {
		t.Fatal(err)
	}
	for attempt := 0; attempt < 2; attempt++ {
		store, err = Open(path)
		if err != nil {
			t.Fatal(err)
		}
		var current, previous, tables int
		if err = store.db.QueryRow(`SELECT
           (SELECT json_array_length(value) FROM imported_settings WHERE name='retired-recipients'),
           (SELECT json_array_length(value) FROM imported_settings WHERE name='historical-recipients'),
           (SELECT count(*) FROM sqlite_schema WHERE name='conversation_recipients')`).Scan(&current, &previous, &tables); err != nil || current != 2 || previous != 1 || tables != 0 {
			t.Fatal(current, previous, tables, err)
		}
		if _, _, _, err = store.WorkspaceForUser("old", "empty", false); !errors.Is(err, sql.ErrNoRows) {
			t.Fatal("empty directory still shared", err)
		}
		if attempt == 0 {
			for _, id := range []string{"empty", "live"} {
				chat := domain.Agent{ID: "first-" + id, ProjectID: id, Role: "main"}
				if err = store.Save("agent", chat.ID, id, chat); err != nil {
					t.Fatal(err)
				}
			}
			if err = store.Patch("project", "live", map[string]any{"ownerId": "next"}); err != nil {
				t.Fatal(err)
			}
		}
		for _, id := range []string{"first-empty", "first-live", "a"} {
			for _, user := range []string{"old", "revoked", "owner", "reader"} {
				_, access, err := store.AgentAccess(user, id, false)
				if id == "first-empty" && user == "owner" || id == "a" && user == "reader" {
					if err != nil || (user == "reader" && access.CanWrite()) {
						t.Fatal(id, user, access, err)
					}
				} else if !errors.Is(err, sql.ErrNoRows) {
					t.Fatal("historical share restored", id, user, access, err)
				}
			}
		}
		store.Close()
	}
}
