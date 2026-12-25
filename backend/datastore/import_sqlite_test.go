package datastore

import (
	"bytes"
	"context"
	"database/sql"
	_ "embed"
	"errors"
	"net"
	"os"
	"path/filepath"
	"reflect"
	"syscall"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

//go:embed testdata/v1.sql
var priorDDL string

// Older rewrite fixtures start with the live DDL and undo selected changes.
const previousSessions = "DROP VIEW active_sessions; DROP TRIGGER revoke_sessions; DROP TRIGGER protect_admin; CREATE TABLE legacy_sessions (token_hash TEXT PRIMARY KEY, expires_at TIMESTAMP NOT NULL);"
const previousPolicies = previousSessions + `DROP VIEW release_policy; DROP TABLE released_models; DROP TABLE conversation_policy;
CREATE TABLE IF NOT EXISTS model_policies (
    scope TEXT PRIMARY KEY CHECK(scope IN ('chat','project')),
    configured INTEGER NOT NULL CHECK(configured IN (0,1)),
    defaults TEXT NOT NULL CHECK(json_valid(defaults) AND json_type(defaults)='object')
) STRICT;
CREATE TABLE IF NOT EXISTS model_releases (
    scope TEXT NOT NULL REFERENCES model_policies(scope) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position>=0),
    provider_id TEXT NOT NULL CHECK(provider_id<>''),
    model_id TEXT NOT NULL CHECK(model_id<>''),
    default_effort TEXT NOT NULL,
    PRIMARY KEY(scope,provider_id,model_id),
    UNIQUE(scope,position)
) STRICT;`

const previousRecipients = `CREATE TABLE conversation_recipients (
    group_id TEXT NOT NULL CHECK(group_id<>''),
    user_id TEXT NOT NULL CHECK(user_id<>''),
    permission TEXT NOT NULL CHECK(permission IN ('reader','editor')),
    PRIMARY KEY(group_id,user_id)
) STRICT, WITHOUT ROWID;`

const previousAccounts = previousPolicies + "ALTER TABLE users ADD COLUMN can_create_projects INTEGER NOT NULL DEFAULT 0 CHECK(can_create_projects IN (0,1));"

func priorDatabase(t *testing.T, extra string) (string, string) {
	t.Helper()
	root := t.TempDir()
	source := filepath.Join(root, "old #01.sqlite")
	db, err := sql.Open("sqlite3", source)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	_, err = db.Exec(priorDDL + `
        INSERT INTO users (id,username,name,role,password_hash) VALUES
          ('u','ada','Ada','admin','existing hash'),('r','lea','Lea','user','existing hash');
        INSERT INTO user_sessions VALUES ('hash','u','2099-01-01');
        INSERT INTO short_chat_memory VALUES ('u',1,5,'[]');
        INSERT INTO events(id,type,data) VALUES(90,'old',''),(4,'existing','{}');
        DELETE FROM events WHERE id=90;
        INSERT INTO private_ssh_keys(id,x509_data) VALUES(71,x'0100'),(8,x'000102');
        DELETE FROM private_ssh_keys WHERE id=71;
        INSERT INTO personal_ssh_keys VALUES(8,'u');
        INSERT INTO known_ssh_keys VALUES(x'0102');
        INSERT INTO personal_known_ssh_keys VALUES('u',x'0391');
        INSERT INTO ssh_key_rotations VALUES(8,x'0102','key','routes');
        INSERT INTO settings VALUES('installation-id','stable');
        INSERT INTO sessions VALUES('old','2099-01-01');
        INSERT INTO short_chat_documents VALUES('doc','Buch',x'00FF',2,'2023-02-01');
        INSERT INTO short_chat_reference_sections(rowid,document_id,section,page,text,title)
            VALUES(35,'doc',3,5,'Käfer und Blumen','Buch');
        INSERT INTO attachment_blobs VALUES('solo','','download','{"id":"download","agentId":"solo","size":3}',x'FF0001');
        INSERT INTO resources(kind,id,parent_id,data) VALUES
            ('agent','solo','','{"id":"solo","chatOwnerId":"u","role":"main","chatPinned":true,"requireVpn":true,"executionTarget":"pool:p","repositories":[{"url":"git@example.org:task","readOnly":true}]}'),
            ('project','shared','','{"id":"shared","ownerId":"u","memberIds":["r"],"readOnlyMemberIds":["r"]}'),
            ('agent','main','shared','{"id":"main","projectId":"shared","role":"main"}'),
            ('agent','child','shared','{"id":"child","projectId":"shared","role":"child","parentId":"main"}'),
            ('agent_input','receipt','solo','{"agentId":"solo","id":"receipt","status":"queued"}'),
            ('chat_workspace','remote','solo','{"ownerId":"u","chatId":"solo","memberId":"vm"}'),
            ('short_chat_cleanup','orphan','','{"ownerId":"u","chatId":"deleted","memberId":"vm"}'),
            ('message','m','solo','{"id":"m","role":"user","content":"Grüße","wire":"opaque"}'),
            ('file_change','diff','solo','{"messageId":"m","patch":"first"}'),
            ('tool_activity','m','solo','{"activities":[{"name":"exec"}]}'),
            ('codex_thread','solo','solo','{"threadId":"native"}'),
            ('model','model','provider','{"id":"m"}'),
            ('usage','billed','main','{"id":"billed","providerId":"p"}'),
            ('machine','vm','','{"id":"vm"}'),
            ('git_account','git','','{"id":"git"}'),
            ('unrecognized','future','',' { "opaque": [null, 8, true] } ');
        UPDATE resources SET created_at='2026-07-14 08:04:12.123456789+00:00' WHERE kind='message';
    ` + extra)
	if err != nil {
		t.Fatal(err)
	}
	key := bytes.Repeat([]byte{77}, 32)
	if err := os.WriteFile(source+".credentials.key", key, 0600); err != nil {
		t.Fatal(err)
	}
	const name = "agent-ssh/solo/hybrid"
	sealed := legacyCipher(t, key).Seal(nil, nil, []byte("historical secret"), []byte("zentrale/credential/v1/"+name))
	if _, err := db.Exec("INSERT INTO credential_records VALUES (?,?)", name, sealed); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(source+".codex/session", 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(source+".codex/session/rollout.jsonl", []byte("recorded"), 0600); err != nil {
		t.Fatal(err)
	}
	return source, filepath.Join(root, "new.sqlite")
}

func TestImportSQLite(t *testing.T) {
	src, dest := priorDatabase(t, "UPDATE users SET can_create_projects=1 WHERE id='r'")
	before, err := os.ReadFile(src)
	if err != nil {
		t.Fatal(err)
	}
	counts, err := ImportSQLite(t.Context(), src, dest)
	if err != nil {
		t.Fatal(err)
	}
	after, err := os.ReadFile(src)
	if err != nil || !bytes.Equal(before, after) {
		t.Fatal("source changed", err)
	}
	if counts["conversations"] != 3 || counts["extensions"] != 1 || counts["resources"] != 16 {
		t.Fatal(counts)
	}
	store, err := Open(dest)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	for _, suffix := range []string{"", ".credentials.key", ".codex/session/rollout.jsonl"} {
		a, err := os.Stat(src + suffix)
		if err != nil {
			t.Fatal(err)
		}
		b, err := os.Stat(dest + suffix)
		if err != nil || b.Mode().Perm()&0077 != 0 || os.SameFile(a, b) {
			t.Fatal("missing or shared file", suffix, err)
		}
	}
	for _, sql := range []string{
		"SELECT count(*) FROM sqlite_schema WHERE name IN ('resources','legacy_sessions')",
		"SELECT count(*)<>1 FROM imported_settings WHERE name='unbound-sessions' AND value->>'$[0][1]'='old' AND value->>'$[0][2]'='2099-01-01'",
		"SELECT count(*) FROM pragma_table_info('users') WHERE name='can_create_projects'",
		"SELECT count(*)<>1 FROM imported_settings WHERE name='historical-project-creation' AND value->>'u'=0 AND value->>'r'=1",
		`SELECT count(*) FROM shared_workspaces WHERE json_type(data,'$.memberIds') IS NOT NULL OR json_type(data,'$.readOnlyMemberIds') IS NOT NULL`,
		"SELECT count(*) FROM pragma_foreign_key_check",
	} {
		var n int
		if err := store.db.QueryRow(sql).Scan(&n); err != nil || n != 0 {
			t.Fatal(sql, n, err)
		}
	}
	if key, err := store.AgentSSHKey("solo", false, false); err != nil || string(key) != "historical secret" {
		t.Fatal("wrong SSH identity", err)
	}
	if n, err := store.AppendEvent("new", "", "{}"); err != nil || n.ID != 91 {
		t.Fatal("event sequence", err)
	}
	if key, err := store.GenerateSSHKey(); err != nil || key.ID != 72 {
		t.Fatal("key sequence", err)
	}
	if _, data, err := store.Attachment("solo", "download"); err != nil || !bytes.Equal(data, []byte{255, 0, 1}) {
		t.Fatal("blob", err)
	}
	if rows, err := store.SearchShortChatDocuments(t.Context(), "Käfer"); err != nil || len(rows) != 1 || rows[0].Page != 5 {
		t.Fatal("FTS", rows, err)
	}
	if a, group, err := store.ConversationHeader("u", "solo", ""); err != nil || group.Permission != "owner" || !a.ChatPinned || !a.RequireVPN || len(a.Repositories) != 1 || !a.Repositories[0].ReadOnly {
		t.Fatal("chat", err)
	}
	for _, id := range []string{"main", "child"} {
		if _, group, err := store.ConversationHeader("r", id, ""); err != nil || group.Permission != "reader" || group.CanWrite() {
			t.Fatal("read-only access", id, err)
		}
	}
	if _, _, err := store.ConversationHeader("r", "solo", ""); !errors.Is(err, sql.ErrNoRows) {
		t.Fatal("cross-account access")
	}
	if rows, err := store.TranscriptBefore("solo", 100, ""); err != nil || len(rows) != 1 || rows[0]["wire"] != "opaque" {
		t.Fatal("history", err)
	}
	if receipts, err := store.RecoverableAgentInputs("solo"); err != nil || len(receipts) != 1 {
		t.Fatal("queue", err)
	}
	if pending, err := store.PendingCleanup("short_chat_cleanup"); err != nil || len(pending) != 1 {
		t.Fatal("outbox", err)
	}
	var raw string
	if err := store.db.QueryRow("SELECT data FROM extensions WHERE id='future'").Scan(&raw); err != nil || raw != ` { "opaque": [null, 8, true] } ` {
		t.Fatal("extension changed", err)
	}
	if _, err := ImportSQLite(t.Context(), src, dest); err == nil {
		t.Fatal("overwrote target")
	}
}

func TestAccountChangesRequireAnActiveAdministratorAtWrite(t *testing.T) {
	store, err := Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	account := func(id string) Account {
		return Account{User: domain.User{ID: id, Username: id, Role: "admin"}, PasswordHash: "fixture"}
	}
	admin, other := account("admin"), account("other")
	if ok, err := store.BootstrapAccount(admin, ""); err != nil || !ok {
		t.Fatal(err)
	}
	if err := store.SaveAccount(admin.ID, other, true); err != nil {
		t.Fatal(err)
	}
	for _, disabled := range []bool{false, true} {
		other.Disabled = disabled
		other.Role = "user"
		if disabled {
			other.Role = "admin"
		}
		if err := store.SaveAccount(admin.ID, other, false); err != nil {
			t.Fatal(err)
		}
		if err := store.SaveAccount(other.ID, account("new"), true); err == nil {
			t.Fatal("created a user with stale admin privileges")
		}
		if err := store.SaveAccount(other.ID, admin, false); err == nil {
			t.Fatal("edited an account with stale admin privileges")
		}
	}
	wrong := account("foreign")
	wrong.PasswordHash, wrong.OIDCIssuer, wrong.OIDCSubject = "", "https://example.org", "123"
	if err := store.SaveAccount(admin.ID, wrong, true); err == nil {
		t.Fatal("changed authentication mode")
	}
}

func TestUpgradeUnboundAndLiveSessions(t *testing.T) {
	path := filepath.Join(t.TempDir(), "v12.sqlite")
	store, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	_, err = store.db.Exec(previousSessions + `
        INSERT INTO legacy_sessions VALUES('anonymous','2099-01-01');
        INSERT INTO users(id,username,name,role,password_hash) VALUES('u','ada','Ada','admin','original');
        INSERT INTO account_sessions VALUES('live','u','2099-01-01');
        PRAGMA user_version=12;`)
	store.Close()
	if err != nil {
		t.Fatal(err)
	}
	store, err = Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	var old string
	if err := store.db.QueryRow("SELECT value->>'$[0][1]' FROM imported_settings WHERE name='unbound-sessions'").Scan(&old); err != nil || old != "anonymous" {
		t.Fatal(old, err)
	}
	for _, hash := range []string{"anonymous", "live"} {
		want := hash == "live"
		ok, err := store.UserSessionValid(hash)
		if err != nil || ok != want {
			t.Fatal(hash, ok, err)
		}
		if _, err := store.SessionUser(hash, "", "u"); (err == nil) != want {
			t.Fatal(hash, err)
		}
	}
	prior, err := store.UserAccount("u")
	if err != nil {
		t.Fatal(err)
	}
	updated := prior
	updated.Name = "Ada Lovelace"
	updated.PasswordHash = ""
	if err := store.SaveAccount("u", updated, false); err != nil {
		t.Fatal(err)
	}
	if user, err := store.SessionUser("live", "", "u"); err != nil || user.Name != updated.Name {
		t.Fatal(user, err)
	}
	updated.PasswordHash = "new"
	if err := store.SaveAccount("u", updated, false); err != nil {
		t.Fatal(err)
	}
	if valid, err := store.UserSessionValid("live"); err != nil || valid {
		t.Fatal("old session survived", err)
	}
	if err := store.CreateUserSession("racing", prior, time.Now().Add(time.Hour)); !errors.Is(err, sql.ErrNoRows) {
		t.Fatal("accepted obsolete credential", err)
	}
	if err := store.CreateUserSession("new", updated, time.Now().Add(time.Hour)); err != nil {
		t.Fatal(err)
	}
	if _, err = store.db.Exec("UPDATE users SET disabled=1; UPDATE users SET disabled=0;"); err != nil {
		t.Fatal(err)
	}
	if valid, err := store.UserSessionValid("new"); err != nil || valid {
		t.Fatal("re-enabled account revived the session", err)
	}
}

func TestRetireCreationFlagWithoutRestoringMembership(t *testing.T) {
	path := filepath.Join(t.TempDir(), "v8.sqlite")
	store, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	_, err = store.db.Exec(previousRecipients + previousAccounts + `
        INSERT INTO users(id,username,name,role,password_hash,can_create_projects,monthly_cost_limit)
        VALUES ('u','ada','Ada','user','existing-hash',1,12.5);
        INSERT INTO account_sessions VALUES('session','u','2099-01-01');
        INSERT INTO imported_settings VALUES ('historical-recipients','[["group","u","editor"]]');
        INSERT INTO shared_workspaces(kind,id,data) VALUES ('project','group','{"id":"group","ownerId":"owner"}');
        INSERT INTO conversations(kind,id,parent_id,data) VALUES ('agent','chat','group','{"id":"chat","projectId":"group"}');
        PRAGMA user_version=8;`)
	store.Close()
	if err != nil {
		t.Fatal(err)
	}
	for attempt := 0; attempt < 2; attempt++ {
		store, err = Open(path)
		if err != nil {
			t.Fatal(err)
		}
		u, err := store.UserAccount("u")
		if err != nil || u.Role != "user" || u.PasswordHash != "existing-hash" || u.MonthlyCostLimit != 12.5 {
			t.Fatal("account changed", err)
		}
		if ok, err := store.UserSessionValid("session"); err != nil || !ok {
			t.Fatal("session lost", err)
		}
		if _, _, err := store.ConversationHeader("u", "chat", ""); !errors.Is(err, sql.ErrNoRows) {
			t.Fatal("revocation lost", err)
		}
		var flags, grants int
		if err := store.db.QueryRow(`SELECT value->>'u',(SELECT count(*) FROM target_grants)
                FROM imported_settings WHERE name='historical-project-creation'`).Scan(&flags, &grants); err != nil || flags != 1 || grants != 0 {
			t.Fatal(flags, grants, err)
		}
		store.Close()
	}
}

func TestImportSQLiteFailsClosed(t *testing.T) {
	for _, name := range []string{"cancelled", "key pipe", "linked WAL", "missing key", "wrong key", "unrecognized table", "unrecognized column", "generated column", "substituted view", "invalid policy", "ambiguous target", "malformed permissions", "invalid creation flag", "invalid retention", "link", "already current"} {
		t.Run(name, func(t *testing.T) {
			ctx := t.Context()
			src, dest := priorDatabase(t, map[string]string{
				"invalid creation flag": "UPDATE users SET can_create_projects=2 WHERE id='u'",
				"malformed permissions": `UPDATE resources SET data=json_set(data,'$.readOnlyMemberIds','r') WHERE id='shared';`,
				"ambiguous target":      `INSERT INTO settings VALUES ('short_chat_execution','{"local":true,"machineId":"m"}');`,
				"invalid retention":     `INSERT INTO settings VALUES ('short_chat_execution','{"retentionDays":-1}');`,
				"invalid policy":        "INSERT INTO settings VALUES ('model_presets:chat','{broken');",
				"unrecognized table":    "CREATE TABLE other(id TEXT);",
				"generated column":      "ALTER TABLE resources ADD COLUMN secret TEXT AS (id);",
				"substituted view":      "DROP TABLE known_ssh_keys; CREATE VIEW known_ssh_keys AS SELECT NULL AS x509_data WHERE 0;",
				"unrecognized column":   "ALTER TABLE resources ADD COLUMN secret TEXT;",
				"already current":       "PRAGMA user_version=2;",
			}[name])
			var err error
			switch name {
			case "cancelled":
				var cancel context.CancelFunc
				ctx, cancel = context.WithCancel(ctx)
				cancel()
			case "linked WAL":
				err = os.Symlink(src, src+"-wal")
			case "key pipe":
				if err = os.Remove(src + ".credentials.key"); err == nil {
					err = syscall.Mkfifo(src+".credentials.key", 0600)
				}
			case "missing key":
				err = os.Remove(src + ".credentials.key")
			case "wrong key":
				err = os.WriteFile(src+".credentials.key", make([]byte, 32), 0600)
			case "link":
				err = os.Symlink(src, src+".codex/session/unexpected")
			}
			if err != nil {
				t.Fatal(err)
			}
			if _, err := ImportSQLite(ctx, src, dest); err == nil {
				t.Fatal("partial migration accepted")
			}
			checkFailedImport(t, dest, "none")
		})
	}
}

func checkFailedImport(t *testing.T, dest, existing string) {
	t.Helper()
	for _, suffix := range []string{"", ".credentials.key", ".codex", "-wal", "-shm", "-journal", ".wal"} {
		if suffix == existing {
			if data, err := os.ReadFile(dest + suffix); err != nil || string(data) != "foreign" {
				t.Fatal("foreign file changed", suffix, err)
			}
		} else if _, err := os.Lstat(dest + suffix); !os.IsNotExist(err) {
			t.Fatal("left partial destination", suffix, err)
		}
	}
	if paths, err := filepath.Glob(filepath.Join(filepath.Dir(dest), ".zentrale-import-*")); err != nil || len(paths) > 0 {
		t.Fatal("left staging files", paths, err)
	}
}

func TestImportProtectsSourceCompanions(t *testing.T) {
	src, dest := priorDatabase(t, "")
	before, err := os.ReadFile(src)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(src+".codex", dest); err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{src + "-wal", src + "-journal", src + "-shm", src + ".wal", filepath.Join(dest, "db")} {
		if _, err := ImportSQLite(t.Context(), src, path); err == nil {
			t.Fatal("accepted overlapping path", path)
		}
		checkFailedImport(t, path, "none")
	}
	if after, err := os.ReadFile(src); err != nil || !bytes.Equal(before, after) {
		t.Fatal("source changed", err)
	}
	if state, err := os.ReadFile(src + ".codex/session/rollout.jsonl"); err != nil || string(state) != "recorded" {
		t.Fatal("native history changed", err)
	}
}

func TestImportDestinationClaimedDuringCopy(t *testing.T) {
	for _, suffix := range []string{"", "-wal", ".credentials.key", ".codex"} {
		t.Run("db"+suffix, func(t *testing.T) {
			src, dest := priorDatabase(t, "")
			stage, _, err := beginImport(src, dest, false)
			if err != nil {
				t.Fatal(err)
			}
			defer checkFailedImport(t, dest, suffix)
			defer stage.close()
			if _, err := stage.migrate(t.Context()); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(dest+suffix, []byte("foreign"), 0600); err != nil {
				t.Fatal(err)
			}
			if err := stage.publish(t.Context()); err == nil {
				t.Fatal("published despite conflicting file")
			}
		})
	}
}

func TestImportSQLiteWithUncheckpointedWAL(t *testing.T) {
	src, dst := priorDatabase(t, "")
	writer, err := sql.Open("sqlite3", src)
	if err != nil {
		t.Fatal(err)
	}
	defer writer.Close()
	if _, err := writer.Exec("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; INSERT INTO settings VALUES ('late','committed')"); err != nil {
		t.Fatal(err)
	}
	wal, err := os.ReadFile(src + "-wal")
	if err != nil || len(wal) <= 32 {
		t.Fatal("no WAL frames", err)
	}
	if _, err := ImportSQLite(t.Context(), src, dst); err != nil {
		t.Fatal(err)
	}
	after, err := os.ReadFile(src + "-wal")
	if err != nil || !bytes.Equal(wal, after) {
		t.Fatal("original WAL changed", err)
	}
	store, err := Open(dst)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	if got, err := store.Setting("late"); err != nil || got != "committed" {
		t.Fatal("lost WAL commit", got, err)
	}
}

func TestStartupRejectsLegacyAndIncompleteDatabases(t *testing.T) {
	src, dst := priorDatabase(t, "")
	if err := os.Chmod(src, 0640); err != nil {
		t.Fatal(err)
	}
	before, err := os.ReadFile(src)
	if err != nil {
		t.Fatal(err)
	}
	if store, err := Open(src); err == nil {
		store.Close()
		t.Fatal("legacy database opened")
	}
	after, err := os.ReadFile(src)
	info, statErr := os.Stat(src)
	if err != nil || statErr != nil || !bytes.Equal(before, after) || info.Mode().Perm() != 0640 {
		t.Fatal("legacy database changed", err, statErr)
	}
	store, err := Open(dst)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := store.db.Exec("DROP TABLE transcript"); err != nil {
		t.Fatal(err)
	}
	store.Close()
	if store, err := Open(dst); err == nil {
		store.Close()
		t.Fatal("replaced missing transcript with an empty table")
	}
}

func TestImportModelPolicies(t *testing.T) {
	const original = ` { "configured":true, "presets":[
        {"providerId":"p","modelId":"m","reasoningLevel":"low"},
        {"providerId":"p","modelId":"m","reasoningLevel":"high"},
        {"providerId":"q","modelId":"m","reasoningLevel":"medium"}],
        "defaults":{"main":{"providerId":"p","modelId":"m","reasoningLevel":"high"},
        "approver":{"providerId":"p","modelId":"m","reasoningLevel":"low"}}, "extra":42 } `
	const shared = `{"configured":true,"presets":[
        {"providerId":"p","modelId":"m","reasoningLevel":"low"},
        {"providerId":"q","modelId":"m"},
        {"providerId":"q","modelId":"additional"}]}`
	src, dst := priorDatabase(t, `INSERT INTO settings VALUES
        ('model_presets:chat','`+original+`'),
        ('model_presets:project','`+shared+`');`)
	if _, err := ImportSQLite(t.Context(), src, dst); err != nil {
		t.Fatal(err)
	}
	s, err := Open(dst)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	primary := domain.ModelChoice{ProviderID: "p", ModelID: "m", ReasoningLevel: "high"}
	reviewer := primary
	reviewer.ReasoningLevel = "low"
	expect := domain.ModelPresetPolicy{
		Revision:   1,
		Configured: true,
		Presets:    []domain.ModelChoice{primary, {ProviderID: "q", ModelID: "m", ReasoningLevel: "medium"}},
		Defaults:   domain.ModelDefaults{Main: primary, Approver: reviewer},
	}
	check := func() {
		t.Helper()
		actual, err := s.ModelPolicy()
		if err != nil || !reflect.DeepEqual(actual, expect) {
			t.Fatal("grants changed", actual, err)
		}
		var archived string
		if err := s.db.QueryRow("SELECT value FROM imported_settings WHERE name='model_presets:project'").Scan(&archived); err != nil || archived != shared {
			t.Fatal("original workspace policy lost", archived, err)
		}
	}
	check()
	if old, err := s.Setting("model_presets:chat"); err != nil || old != "" {
		t.Fatal("two active policies", err)
	}
	bad := expect
	bad.Defaults.Main = reviewer
	bad.Presets = append(bad.Presets, reviewer)
	if err := s.SaveModelPolicy(bad); err == nil {
		t.Fatal("duplicate provider/model accepted")
	}
	check()
	expect.Presets = []domain.ModelChoice{}
	expect.Defaults = domain.ModelDefaults{}
	if err := s.SaveModelPolicy(expect); err != nil {
		t.Fatal(err)
	}
	expect.Revision++
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	s, err = Open(dst)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	check()
	var raw string
	if err := s.db.QueryRow("SELECT value FROM imported_settings WHERE name='model_presets:chat'").Scan(&raw); err != nil || raw != original {
		t.Fatal("lost original policy", err)
	}
}

func TestPolicyUpgradeCannotReinstateARevokedModel(t *testing.T) {
	for _, v11 := range []bool{false, true} {
		path := filepath.Join(t.TempDir(), "prior.sqlite")
		const chat = `{"configured":true,"presets":[{"providerId":"a","modelId":"b"}]}`
		const denied = `{"configured":true,"presets":[]}`
		if v11 {
			s, err := Open(path)
			if err != nil {
				t.Fatal(err)
			}
			_, err = s.db.Exec(previousPolicies + `
              INSERT INTO shared_workspaces(kind,id,data) VALUES ('project','old','{"id":"old"}');
              INSERT INTO imported_settings VALUES ('model_presets:project','` + chat + `');
              INSERT INTO model_policies VALUES ('chat',1,'{}'),('project',1,'{}');
              INSERT INTO model_releases VALUES ('chat',0,'a','b','low');
              INSERT INTO settings VALUES ('model_defaults:project:u','old');
              PRAGMA user_version=11;`)
			s.Close()
			if err != nil {
				t.Fatal(err)
			}
		} else {
			src, dst := priorDatabase(t, `INSERT INTO settings VALUES
                ('model_presets:chat','`+chat+`'),('model_presets:project','`+denied+`'),
                ('model_defaults:project:u','old');`)
			if _, err := ImportSQLite(t.Context(), src, dst); err != nil {
				t.Fatal(err)
			}
			path = dst
		}
		for range 2 {
			s, err := Open(path)
			if err != nil {
				t.Fatal(err)
			}
			current, err := s.ModelPolicy()
			if err != nil || !current.Configured || len(current.Presets) != 0 {
				t.Fatal("empty policy widened", v11, current, err)
			}
			if key, err := s.Setting("model_defaults:project:u"); err != nil || key != "" {
				t.Fatal(key, err)
			}
			var archived string
			if err = s.db.QueryRow("SELECT value FROM imported_settings WHERE name='model_defaults:project:u'").Scan(&archived); err != nil || archived != "old" {
				t.Fatal("lost personal setting", err)
			}
			s.Close()
		}
	}
}

func TestImportSQLiteLeavesWorkerIPCBehind(t *testing.T) {
	source, destination := priorDatabase(t, "")
	const temp = "session/tmp/arg0-linux/codex-arg0ABCDEF"
	if err := os.MkdirAll(filepath.Join(source+".codex", temp), 0700); err != nil {
		t.Fatal(err)
	}
	for _, alias := range []string{"applypatch", "apply_patch", "codex-linux-sandbox"} {
		if err := os.Symlink("/not/a/worker", filepath.Join(source+".codex", temp, alias)); err != nil {
			t.Fatal(err)
		}
	}
	// Use a short path for the UNIX socket even on deeply nested CI hosts.
	root, err := os.MkdirTemp("", "ipc-")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(root)
	sock, err := net.ListenUnix("unix", &net.UnixAddr{Name: filepath.Join(root, "sock"), Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	defer sock.Close()
	if err := os.Rename(filepath.Join(root, "sock"), source+".codex/.api-socket"); err != nil {
		t.Fatal(err)
	}
	if _, err := ImportSQLite(t.Context(), source, destination); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{".api-socket", temp + "/apply_patch", temp + "/applypatch", temp + "/codex-linux-sandbox"} {
		if _, err := os.Lstat(filepath.Join(destination+".codex", name)); !os.IsNotExist(err) {
			t.Fatal("copied worker artifact", name, err)
		}
	}
	if data, err := os.ReadFile(destination + ".codex/session/rollout.jsonl"); err != nil || string(data) != "recorded" {
		t.Fatal("missing history", err)
	}
}

func TestImportTargetGrants(t *testing.T) {
	const original = `["machine:vm","pool:farm","machine:gone","machine:vm","machine:jump","machine:personal"]`
	src, dst := priorDatabase(t, `INSERT INTO settings VALUES ('project_targets:u','`+original+`'),('project_targets:removed','["machine:vm"]');
    INSERT INTO resources(kind,id,data) VALUES
        ('pool','farm','{"id":"farm"}'),
        ('machine','jump','{"id":"jump","jumpHostOnly":true}'),
        ('machine','personal','{"id":"personal","ownerId":"r"}');`)
	if _, err := ImportSQLite(t.Context(), src, dst); err != nil {
		t.Fatal(err)
	}
	store, err := Open(dst)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	var raw string
	if err := store.db.QueryRow("SELECT value FROM imported_settings WHERE name='project_targets:u'").Scan(&raw); err != nil || raw != original {
		t.Fatal("missing original grant list", err)
	}
	check := func(expected ...string) {
		t.Helper()
		grants, err := store.TargetGrants("u")
		if err != nil || !reflect.DeepEqual(grants, expected) {
			t.Fatal(grants, expected, err)
		}
	}
	check("machine:vm", "pool:farm")
	if _, yes, err := store.TargetAccess("u", "machine", "vm"); !yes || err != nil {
		t.Fatal("missing active grant", err)
	}
	if _, yes, err := store.TargetAccess("r", "machine", "vm"); yes || err != nil {
		t.Fatal("grant crossed account boundary", err)
	}
	for _, grant := range []string{"machine:gone", "machine:personal", "machine:jump", "source:vm"} {
		if err := store.SaveTargetGrants("u", []string{"machine:vm", grant}); err == nil {
			t.Fatal("accepted", grant)
		}
		check("machine:vm", "pool:farm")
	}
	if err := store.DropMachine("vm"); err != nil {
		t.Fatal(err)
	}
	if err := store.AddMachine(domain.Machine{ID: "vm"}); err != nil {
		t.Fatal(err)
	}
	check("pool:farm")
	if err := store.Patch("pool", "farm", map[string]any{"ownerId": "r"}); err != nil {
		t.Fatal(err)
	}
	if err := store.Patch("pool", "farm", map[string]any{"ownerId": ""}); err != nil {
		t.Fatal(err)
	}
	check()
	if err := store.SaveTargetGrants("u", []string{"machine:vm", "machine:vm"}); err != nil {
		t.Fatal(err)
	}
	check("machine:vm")
	if err := store.Patch("machine", "vm", map[string]any{"jumpHostOnly": true}); err != nil {
		t.Fatal(err)
	}
	check()
}

func TestConversationDefaultsUpgrade(t *testing.T) {
	for _, tt := range []struct {
		name, raw, upgrade string
		want               ShortChatSettings
	}{
		{"import", `{"retentionDays":90,"poolId":"east"}`, "", ShortChatSettings{90, 7, "pool:east"}},
		{"v2", `{"local":true,"vmLifetimeDays":30}`, "DROP TABLE conversation_grants; PRAGMA user_version=2;", ShortChatSettings{45, 30, "local"}},
		{"v3", `{"machineId":"atlas","local":false,"poolId":"","retentionDays":0}`, "DROP TABLE conversation_grants; CREATE TABLE conversation_grants(conversation_id TEXT,user_id TEXT,workspace_id TEXT,permission TEXT); PRAGMA user_version=3;", ShortChatSettings{45, 7, "machine:atlas"}},
	} {
		t.Run(tt.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "existing.sqlite")
			if tt.upgrade == "" {
				src, dst := priorDatabase(t, "INSERT INTO settings VALUES('short_chat_execution','"+tt.raw+"')")
				if _, err := ImportSQLite(t.Context(), src, dst); err != nil {
					t.Fatal(err)
				}
				path = dst
			} else {
				store, err := Open(path)
				if err != nil {
					t.Fatal(err)
				}
				if err = store.SetSetting("short_chat_execution", tt.raw); err != nil {
					t.Fatal(err)
				}
				if _, err = store.db.Exec(previousAccounts + "DROP VIEW conversation_settings; DROP TABLE conversation_defaults;" + tt.upgrade); err != nil {
					t.Fatal(err)
				}
				if err = store.Close(); err != nil {
					t.Fatal(err)
				}
			}
			store, err := Open(path)
			if err != nil {
				t.Fatal(err)
			}
			defer store.Close()
			var raw string
			if err = store.db.QueryRow("SELECT value FROM imported_settings WHERE name='short_chat_execution'").Scan(&raw); err != nil || raw != tt.raw {
				t.Fatalf("lost original settings: %q, %v", raw, err)
			}
			if err = store.SaveConversationSettings(ShortChatSettings{3651, 7, "disabled"}); err == nil {
				t.Fatal("excessive retention accepted")
			}
			if got, err := store.ConversationSettings(); err != nil || got != tt.want {
				t.Fatalf("got %+v (%v), want %+v", got, err, tt.want)
			}
		})
	}
}

func TestModelCatalogUpgradeAndEstimateLifetime(t *testing.T) {
	const records = `(kind,id,parent_id,data) VALUES
        ('provider','team:lab','','{"id":"team:lab","kind":"openai"}'),
        ('model','team:lab:chat:2','team:lab','{"id":"chat:2","name":"Original","contextWindow":1024}'),
        ('model_metadata','team:lab:chat:2','team:lab','{"contextWindow":65536,"inputPrice":0.00125,"cachedPrice":0.0004,"outputPrice":0.5,"pricesKnown":true,"id":"ignored","name":"ignored"}'),
        ('model','team:lab:wrong','team','{"id":"wrong","providerId":"team:lab","name":"Mismatched"}');`
	for _, v := range []string{"original", "v10"} {
		t.Run(v, func(t *testing.T) {
			var path string
			if v == "original" {
				src, dst := priorDatabase(t, "INSERT INTO resources"+records)
				if _, err := ImportSQLite(t.Context(), src, dst); err != nil {
					t.Fatal(err)
				}
				path = dst
			} else {
				path = filepath.Join(t.TempDir(), "prior.sqlite")
				s, err := Open(path)
				if err != nil {
					t.Fatal(err)
				}
				if _, err = s.db.Exec(previousPolicies + "DROP TRIGGER forget_provider_models;DROP TABLE discovered_models; DROP TABLE model_estimates;INSERT INTO model_catalog" + records + "PRAGMA user_version=10"); err != nil {
					t.Fatal(err)
				}
				s.Close()
			}
			s, err := Open(path)
			if err != nil {
				t.Fatal(err)
			}
			defer s.Close()
			const provider = "team:lab"
			choice := domain.ModelChoice{ProviderID: provider, ModelID: "chat:2"}
			check := func(name string) {
				t.Helper()
				selection, err := s.ModelSelection(false, choice)
				m := selection.Model
				if err != nil || m.ID != choice.ModelID || m.Name != name || m.ContextWindow != 65536 || !m.PricesKnown || !m.MetadataEstimated || m.InputPrice != 0.00125 {
					t.Fatal("estimate not scoped to the model", selection, err)
				}
				rows, err := s.SearchProjectModels(provider, "", "", 10, 0)
				if err != nil || len(rows) != 1 || rows[0]["name"] != name {
					t.Fatal(rows, err)
				}
			}
			check("Original")
			if err := s.ClearModels(provider); err != nil {
				t.Fatal(err)
			}
			if err := s.SaveModelEstimate(provider, choice.ModelID, domain.ModelMetadata{ContextWindow: 2048}); !errors.Is(err, sql.ErrNoRows) {
				t.Fatal("changed an absent model", err)
			}
			entry := domain.LanguageModel{ID: choice.ModelID, ProviderID: provider, Name: "Rediscovered"}
			if err := s.PublishModels(provider, entry, entry); err != nil {
				t.Fatal(err)
			}
			check("Rediscovered")
			var account domain.Provider
			if err := s.Load("provider", provider, &account); err != nil || account.ModelCount != 1 || account.CatalogStatus != "ready" {
				t.Fatal(account, err)
			}
			if err := s.PublishModels(provider, domain.LanguageModel{ID: "first"}, domain.LanguageModel{ID: "second", ProviderID: "team"}); err == nil {
				t.Fatal("published mixed provider results")
			}
			check("Rediscovered")
			if err := s.Remove("provider", provider); err != nil {
				t.Fatal(err)
			}
			var n int
			if err := s.db.QueryRow("SELECT (SELECT count(*) FROM discovered_models)+(SELECT count(*) FROM model_estimates)").Scan(&n); err != nil || n != 0 {
				t.Fatal("provider deletion left catalog records", n, err)
			}
		})
	}
}

func TestImportSQLiteTreatsFilenameAsData(t *testing.T) {
	source, target := priorDatabase(t, "")
	name := source + "%23?mode=memory#bad"
	for _, suffix := range []string{"", ".codex", ".credentials.key"} {
		if err := os.Rename(source+suffix, name+suffix); err != nil {
			t.Fatal(err)
		}
	}
	counts, err := ImportSQLite(t.Context(), name, target)
	if err != nil || counts["credential_records"] != 1 {
		t.Fatal(counts, err)
	}
	if _, err := os.Stat(source); !os.IsNotExist(err) {
		t.Fatal("opened a different source", err)
	}
}
