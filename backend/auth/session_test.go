package auth

import (
	"database/sql"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/go-jose/go-jose/v4"
	"github.com/go-jose/go-jose/v4/jwt"
	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

func TestSessionJWTExpiryAndRestart(t *testing.T) {
	for _, tc := range []struct {
		name, issuer string
		lifetime     time.Duration
	}{
		{name: "password", lifetime: 7 * 24 * time.Hour},
		{name: "oidc", issuer: "https://login.example.org", lifetime: 4 * time.Hour},
	} {
		t.Run(tc.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "zentrale.db")
			open := func() *Service {
				t.Helper()
				store, err := datastore.Open(path)
				if err != nil {
					t.Fatal(err)
				}
				t.Cleanup(func() { _ = store.Close() })
				s, err := NewWithIssuer(store, "", tc.issuer)
				if err != nil {
					t.Fatal(err)
				}
				return s
			}

			initial := open()
			var token string
			var err error
			if tc.issuer == "" {
				const password = "session lifetime fixture"
				if err := initial.Setup(password); err != nil {
					t.Fatal(err)
				}
				token, err = initial.Login(password, "client")
			} else {
				token, err = initial.LoginOIDC(tc.issuer, "fixture-subject", "alice", "Alice")
			}
			if err != nil || !initial.Valid(token) {
				t.Fatalf("sign-in did not create a valid session: %v", err)
			}

			// An independent verifier checks the signed cookie contract.
			parsed, err := jwt.ParseSigned(token, []jose.SignatureAlgorithm{jose.HS256})
			if err != nil {
				t.Fatal(err)
			}
			var claims jwt.Claims
			err = parsed.Claims(initial.sessionKey[:], &claims)
			if err != nil || claims.IssuedAt == nil || claims.Expiry == nil || claims.Issuer != "zentrale" || claims.ID == "" || claims.Subject != domain.InitialUserID ||
				claims.Expiry.Time().Sub(claims.IssuedAt.Time()) != tc.lifetime {
				t.Fatalf("the signed session must expire after %s: %v", tc.lifetime, err)
			}

			if err := initial.Store.Close(); err != nil {
				t.Fatal(err)
			}
			reopened := open()
			if !reopened.Valid(token) {
				t.Fatal("reopening the database invalidated a live session")
			}

			account, err := reopened.Store.UserAccount(domain.InitialUserID)
			if err != nil {
				t.Fatal(err)
			}
			// The JWT expiry must be honored even if a database receipt exists.
			signer, err := jose.NewSigner(jose.SigningKey{Algorithm: jose.HS256, Key: reopened.sessionKey[:]}, (&jose.SignerOptions{}).WithType("JWT"))
			if err != nil {
				t.Fatal(err)
			}
			for _, test := range []struct {
				name  string
				edit  func(*jwt.Claims)
				valid bool
			}{
				{"signed session", func(c *jwt.Claims) { c.ID = "another-session" }, true},
				{"expired", func(c *jwt.Claims) {
					c.IssuedAt = jwt.NewNumericDate(time.Now().Add(-time.Hour))
					c.Expiry = jwt.NewNumericDate(time.Now().Add(-time.Minute))
				}, false},
				{"missing expiry", func(c *jwt.Claims) { c.Expiry = nil }, false},
				{"no ID", func(c *jwt.Claims) { c.ID = "" }, false},
				{"other account", func(c *jwt.Claims) { c.Subject = "other" }, false},
				{"other issuer", func(c *jwt.Claims) { c.Issuer = "other" }, false},
				{"future", func(c *jwt.Claims) { c.NotBefore = jwt.NewNumericDate(time.Now().Add(time.Hour)) }, false},
			} {
				t.Run(test.name, func(t *testing.T) {
					next := claims
					test.edit(&next)
					signed, err := jwt.Signed(signer).Claims(next).Serialize()
					if err != nil {
						t.Fatal(err)
					}
					if err := reopened.Store.CreateUserSession(TokenHash(signed), account, time.Now().Add(time.Hour)); err != nil {
						t.Fatal(err)
					}
					user, receipt := reopened.Session(signed)
					if test.valid {
						if receipt != TokenHash(signed) || user.ID != domain.InitialUserID {
							t.Fatal("valid session rejected")
						}
					} else if receipt != "" || user.ID != "" {
						t.Fatal("invalid session had an identity")
					}
				})
			}

			if err := reopened.Logout(token); err != nil {
				t.Fatal(err)
			}
			if reopened.Valid(token) {
				t.Fatal("logged-out JWT was honored")
			}
		})
	}
}

func TestFirstSessionKeyInvalidatesLegacyOpaqueReceipts(t *testing.T) {
	store := testStore(t)
	account := initialAccount(DefaultUsername, "legacy-hash")
	if created, err := store.BootstrapAccount(account, ""); err != nil || !created {
		t.Fatalf("could not seed an earlier installation: %v", err)
	}
	legacy := TokenHash("a session from the previous version")
	if err := store.CreateUserSession(legacy, account, time.Now().Add(time.Hour)); err != nil {
		t.Fatal(err)
	}

	if _, err := New(store, ""); err != nil {
		t.Fatal(err)
	}
	if valid, err := store.UserSessionValid(legacy); err != nil || valid {
		t.Fatalf("legacy session survived initial key creation: %v, %v", valid, err)
	}
}

// Exercise the real offline importer with an active session, including the
// installation key encrypted in the credentials table and its sidecar.
func TestMigratedSession(t *testing.T) {
	root := t.TempDir()
	seed, legacy, current := filepath.Join(root, "seed"), filepath.Join(root, "legacy"), filepath.Join(root, "current")
	store, err := datastore.Open(seed)
	if err != nil {
		t.Fatal(err)
	}
	service, err := NewWithIssuer(store, "", "https://login.example.org")
	if err != nil {
		t.Fatal(err)
	}
	token, err := service.LoginOIDC(service.OIDCIssuer, "subject", "alice", "Alice")
	if err != nil {
		t.Fatal(err)
	}
	if err = store.Close(); err != nil {
		t.Fatal(err)
	}
	ddl, err := os.ReadFile("../datastore/testdata/v1.sql")
	if err != nil {
		t.Fatal(err)
	}
	db, err := sql.Open("sqlite3", legacy)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if _, err = db.Exec(string(ddl)+`
        ATTACH DATABASE ? AS seed;
        INSERT INTO users SELECT id,username,name,role,disabled,1,
            monthly_token_limit,monthly_cost_limit,password_hash,oidc_issuer,oidc_subject FROM seed.users;
        INSERT INTO credential_records SELECT * FROM seed.credential_records;
        INSERT INTO user_sessions SELECT * FROM seed.account_sessions;`, seed); err != nil {
		t.Fatal(err)
	}
	if err = db.Close(); err != nil {
		t.Fatal(err)
	}
	if err = os.Rename(seed+".credentials.key", legacy+".credentials.key"); err != nil {
		t.Fatal(err)
	}
	if _, err = datastore.ImportSQLite(t.Context(), legacy, current); err != nil {
		t.Fatal(err)
	}
	migrated, err := datastore.Open(current)
	if err != nil {
		t.Fatal(err)
	}
	defer migrated.Close()
	auth, err := NewWithIssuer(migrated, "", service.OIDCIssuer)
	if err != nil {
		t.Fatal(err)
	}
	if u, ok := auth.User(token); !ok || u.Username != "alice" {
		t.Fatal("migrated session lost its account")
	}
	if err = auth.Logout(token); err != nil || auth.Valid(token) {
		t.Fatal("migrated session survived logout", err)
	}
}
