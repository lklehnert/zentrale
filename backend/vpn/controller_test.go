package vpn

import (
	"bufio"
	"bytes"
	"encoding/json"
	"net"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/datastore"
)

func mockController(t *testing.T, store *datastore.Instance) *Controller {
	t.Helper()
	client, server := net.Pipe()
	c := &Controller{store: store, conn: client, reader: bufio.NewReader(client)}
	t.Cleanup(c.Close)
	go func() {
		defer server.Close()
		decoder, encoder := json.NewDecoder(server), json.NewEncoder(server)
		state := "off"
		for {
			var cmd struct{ Action, Profile string }
			if decoder.Decode(&cmd) != nil {
				return
			}
			res := reply{Endpoint: "192.0.2.1:51820", DNS: "10.0.0.1", Addresses: "10.0.0.2/32"}
			switch cmd.Action {
			case "disable":
				state = "off"
			case "guard":
				state = "blocked"
			case "probe", "validate":
				if cmd.Profile == "invalid" {
					res.Error = "invalid"
				}
				if cmd.Profile == "unreachable" {
					res.Error = "handshake"
				}
			case "apply":
				if cmd.Profile == "failure" {
					res.Error = "system"
				} else {
					state = "active"
				}
			case "status":
				res.State = state
				if state == "active" {
					res.Handshake = 1700000000
				}
			default:
				res.Error = "system"
			}
			if encoder.Encode(res) != nil {
				return
			}
		}
	}()
	return c
}

func TestLifecycleAndProtectedCredentials(t *testing.T) {
	path := filepath.Join(t.TempDir(), "db.sqlite")
	db, err := datastore.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	c := mockController(t, db)
	const secret = "PrivateKey = private-test-value-not-for-the-ui"
	change := func(action, profile, state string) VPNSettings {
		t.Helper()
		s, err := c.Change(t.Context(), action, profile)
		if err != nil || s.State != state || !s.Available {
			t.Fatalf("%s: %v %v", action, s, err)
		}
		raw, _ := json.Marshal(s)
		if bytes.Contains(raw, []byte(secret)) {
			t.Fatal("secret in status")
		}
		return s
	}
	change("probe", secret, "verified")
	if s, _ := c.Status(); s.Configured {
		t.Fatal("probe saved profile")
	}
	change("save", secret, "off")
	if s := change("enable", "", "active"); !s.Configured || !s.Enabled || s.LastHandshake == "" {
		t.Fatal(s)
	}
	for _, op := range [][2]string{{"delete", ""}, {"save", "bad"}, {"enable", "unreachable"}, {"enable", "failure"}, {"probe", "invalid"}, {"enable", strings.Repeat("a", 16385)}, {"unknown", ""}} {
		if _, err := c.Change(t.Context(), op[0], op[1]); err == nil {
			t.Fatal("accepted", op[0])
		}
		if cfg, err := c.load(); err != nil || !cfg.Enabled || cfg.Profile != secret {
			t.Fatal("lost active profile", err)
		}
		if s, err := c.Status(); err != nil || s.State != "active" {
			t.Fatal("lost active policy", err)
		}
	}
	for _, suffix := range []string{"", "-wal"} {
		raw, err := os.ReadFile(path + suffix)
		if err != nil || bytes.Contains(raw, []byte(secret)) {
			t.Fatal("expected encrypted credentials", err)
		}
	}
	c.Close()
	t.Setenv("ZENTRALE_VPN_FD", "")
	t.Setenv("ZENTRALE_VPN_LEGACY", "")
	if _, err := Open(db); err == nil {
		t.Fatal("allowed direct startup")
	}
	resumed := mockController(t, db)
	if err := resumed.restore(); err != nil {
		t.Fatal(err)
	}
	if s, err := resumed.Status(); err != nil || s.State != "active" {
		t.Fatal(s, err)
	}
	c = resumed
	change("enable", "replacement", "active")
	change("disable", "", "off")
	if s := change("delete", "", "off"); s.Configured || s.Enabled {
		t.Fatal(s)
	}
	if _, err := c.Change(t.Context(), "enable", ""); err == nil {
		t.Fatal("deleted profile usable")
	}
}

func TestFailedActivationRemainsBlocked(t *testing.T) {
	db, err := datastore.Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	c := mockController(t, db)
	if _, err = c.Change(t.Context(), "enable", "failure"); err == nil {
		t.Fatal("activation succeeded")
	}
	if s, err := c.Status(); err != nil || s.State != "blocked" || !s.Enabled {
		t.Fatal(s, err)
	}
	if err = mockController(t, db).restore(); err == nil {
		t.Fatal("startup allowed after failure")
	}
	if s, err := c.Change(t.Context(), "disable", ""); err != nil || s.Enabled || s.State != "off" {
		t.Fatal(s, err)
	}
}

func TestProtectedConversationsPinTheTunnel(t *testing.T) {
	db, err := datastore.Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	c := mockController(t, db)
	if _, err := c.Acquire(); err == nil {
		t.Fatal("acquired inactive tunnel")
	}
	if _, err := c.Change(t.Context(), "enable", "fixture"); err != nil {
		t.Fatal(err)
	}
	first, err := c.Acquire()
	if err != nil {
		t.Fatal(err)
	}
	second, err := c.Acquire()
	if err != nil {
		t.Fatal(err)
	}
	first()
	first()
	for _, op := range []string{"disable", "enable", "delete", "save"} {
		if _, err := c.Change(t.Context(), op, "replacement"); err == nil {
			t.Fatal(op)
		}
	}
	second()
	if _, err := c.Change(t.Context(), "disable", ""); err != nil {
		t.Fatal(err)
	}
	if _, err := c.Acquire(); err == nil {
		t.Fatal("unprotected connection after disable")
	}
}
