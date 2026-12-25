package auth

import (
	"database/sql"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

func TestAccountSessionsAndCredentials(t *testing.T) {
	store, err := datastore.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { store.Close() })

	service, err := New(store, "")
	if err != nil {
		t.Fatal(err)
	}
	if err := service.SetupAccount("Alice", "first password", domain.CommitIdentity{Name: "Alice", Email: "alice@example.org"}); err != nil {
		t.Fatal(err)
	}
	adminToken, err := service.LoginAccount("alice", "first password", "alice")
	if err != nil {
		t.Fatal(err)
	}
	admin, ok := service.User(adminToken)
	if !ok || admin.ID != domain.InitialUserID || !admin.IsAdmin() {
		t.Fatalf("unexpected initial principal: %+v", admin)
	}
	bob, err := service.SaveAccount(admin.ID, domain.User{Username: "Bob"}, "bob's password", "")
	if err != nil || bob.Role != domain.RoleUser {
		t.Fatalf("unexpected new account: %+v (%v)", bob, err)
	}
	bobToken, err := service.LoginAccount("bob", "bob's password", "bob")
	if err != nil {
		t.Fatal(err)
	}
	if got, ok := service.User(bobToken); !ok || got.ID != bob.ID {
		t.Fatalf("session is not bound to Bob: %+v", got)
	}
	if _, err := service.SaveAccount(bob.ID, domain.User{Username: "Mallory"}, "another password", ""); err == nil {
		t.Fatal("regular user created an account")
	}
	if _, err := service.SaveAccount(admin.ID, bob, "new bob password", ""); err != nil || service.Valid(bobToken) {
		t.Fatalf("password reset did not revoke session: %v", err)
	}
	bob.Name = "  Bob Jr.  "
	edited, err := service.SaveAccount(admin.ID, bob, "", "")
	if err != nil || edited.Name != "Bob Jr." {
		t.Fatal(edited, err)
	}
	if _, err := service.LoginAccount("bob", "new bob password", "bob"); err != nil {
		t.Fatalf("profile edit replaced credential: %v", err)
	}
	bob.Username = "other"
	if _, err := service.SaveAccount(admin.ID, bob, "", ""); err == nil {
		t.Fatal("renamed an existing account")
	}
	admin.Disabled = true
	if _, err := service.SaveAccount(admin.ID, admin, "", ""); err == nil {
		t.Fatal("disabled the initial admin")
	}
}

func TestLegacyAccountMigration(t *testing.T) {
	root := t.TempDir()
	old, current := filepath.Join(root, "old.sqlite"), filepath.Join(root, "current.sqlite")
	ddl, err := os.ReadFile("../datastore/testdata/v1.sql")
	if err != nil {
		t.Fatal(err)
	}
	db, err := sql.Open("sqlite3", old)
	if err != nil {
		t.Fatal(err)
	}
	// A historical account issued by x/crypto/argon2 before this migration.
	const password = "Wald & Küste 🦀"
	const hash = "$argon2id$v=19$m=65536,t=3,p=2$ZGVtby13aW5kb3dzLTkheA$seP66uHdODGEizcGNHLPWhgaHBiB5vaCuapAV+3gkQ0"
	oldToken := strings.Repeat("x", 43)
	if _, err := db.Exec(string(ddl)+"INSERT INTO settings VALUES('login_argon2id',?); INSERT INTO sessions VALUES(?,'2099-01-01');", hash, TokenHash(oldToken)); err != nil {
		t.Fatal(err)
	}
	if err = db.Close(); err != nil {
		t.Fatal(err)
	}
	if _, err = datastore.ImportSQLite(t.Context(), old, current); err != nil {
		t.Fatal(err)
	}
	store, err := datastore.Open(current)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	if _, err := NewWithIssuer(store, "", "https://login.example.org"); err == nil {
		t.Fatal("an OIDC identity could claim legacy password data before migration")
	}

	if ok, err := store.UserSessionValid(TokenHash(oldToken)); err != nil || ok {
		t.Fatal("unbound session accepted", err)
	}
	service, err := New(store, "")
	if err != nil {
		t.Fatal(err)
	}
	if service.Valid(oldToken) {
		t.Fatal("unbound legacy session still active")
	}
	if token, err := service.Login(password, "legacy"); err != nil || !service.Valid(token) {
		t.Fatalf("legacy password did not migrate: %v", err)
	}
	if _, err := NewWithIssuer(store, "", "https://login.example.org"); err == nil {
		t.Fatal("changed authentication mode on an existing installation")
	}
}

func TestFirstOIDCIdentityOwnsInitialAccount(t *testing.T) {
	store, err := datastore.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { store.Close() })

	const issuer = "https://login.example.org"
	if _, err := NewWithIssuer(store, "present", issuer); err == nil {
		t.Fatal("allowed both login modes")
	}
	service, err := NewWithIssuer(store, "", issuer)
	if err != nil {
		t.Fatal(err)
	}
	if err := service.Setup("local password"); err == nil {
		t.Fatal("allowed password setup in OIDC mode")
	}
	if _, err := service.Login("local password", "client"); err == nil {
		t.Fatal("allowed password login in OIDC mode")
	}
	otherIssuer := "https://other.example.org"
	other, err := NewWithIssuer(store, "", otherIssuer)
	if err != nil {
		t.Fatal(err)
	}
	token, err := service.LoginOIDC(issuer, "stable-subject", "Alice", "Alice Admin")
	if err != nil {
		t.Fatal(err)
	}
	admin, ok := service.User(token)
	if !ok || !admin.IsAdmin() || admin.Username != "alice" {
		t.Fatalf("unexpected initial OIDC principal: %+v", admin)
	}
	if _, err := other.LoginOIDC(otherIssuer, "different-subject", "Alice", "Alice Admin"); err == nil {
		t.Fatal("registered an account from an issuer other than the initial administrator's issuer")
	}
	memberToken, err := service.LoginOIDC(issuer, "different-subject", " Franz.Lehnert ", "Franz Example")
	if err != nil {
		t.Fatal(err)
	}
	member, ok := service.User(memberToken)
	if !ok || member.Role != domain.RoleUser || member.ID == admin.ID ||
		member.Username != "franz.lehnert" || member.Name != "Franz Example" {
		t.Fatalf("unexpected automatically registered account: %+v", member)
	}
	collisionToken, err := service.LoginOIDC(issuer, "colliding-subject", "ALICE", "Another Alice")
	if err != nil {
		t.Fatal(err)
	}
	collision, ok := service.User(collisionToken)
	if !ok || collision.ID == admin.ID || !strings.HasPrefix(collision.Username, "oidc-") {
		t.Fatalf("an occupied preferred username did not get a separate account: %+v", collision)
	}
	repeat, err := service.LoginOIDC(issuer, "different-subject", "changed-preferred-name", "Changed Name")
	if err != nil {
		t.Fatal(err)
	}
	if current, ok := service.User(repeat); !ok || current != member {
		t.Fatalf("changed claims changed the enrolled account: %+v", current)
	}
	if token, err := service.LoginOIDC(issuer, "stable-subject", "new-name", "Alice Admin"); err != nil || !service.Valid(token) {
		t.Fatal(err)
	}

	member.Disabled = true
	if _, err := service.SaveAccount(admin.ID, member, "", ""); err != nil || service.Valid(memberToken) {
		t.Fatalf("disabling a registered account did not revoke its session: %v", err)
	}
	if _, err := service.LoginOIDC(issuer, "different-subject", "Franz.Lehnert", "Franz Example"); err == nil {
		t.Fatal("a disabled identity registered again")
	}
}

func TestConcurrentOIDCFirstLoginsReuseAccounts(t *testing.T) {
	store, err := datastore.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { store.Close() })

	const issuer = "https://login.example.org"
	services := make([]*Service, 6)
	for i := range services {
		services[i], err = NewWithIssuer(store, "", issuer)
		if err != nil {
			t.Fatal(err)
		}
	}
	type result struct {
		subject string
		user    domain.User
		err     error
	}
	start := make(chan struct{})
	results := make(chan result, len(services))
	for i, service := range services {
		go func() {
			<-start
			subject := fmt.Sprintf("subject-%d", i%2)
			token, err := service.LoginOIDC(issuer, subject, "", "")
			user, ok := service.User(token)
			if err == nil && !ok {
				err = fmt.Errorf("session for %s is invalid", subject)
			}
			results <- result{subject, user, err}
		}()
	}
	close(start)

	accounts := map[string]domain.User{}
	for range services {
		result := <-results
		if result.err != nil {
			t.Error(result.err)
			continue
		}
		if previous, found := accounts[result.subject]; found && previous != result.user {
			t.Errorf("different accounts for %s", result.subject)
		}
		accounts[result.subject] = result.user
	}
	users, err := store.Users()
	if err != nil || len(users) != 2 || len(accounts) != 2 || users[0].IsAdmin() == users[1].IsAdmin() {
		t.Fatalf("expected one administrator and one regular account: %+v (%v)", users, err)
	}
}
