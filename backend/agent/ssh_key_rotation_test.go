package agent

import (
	"bytes"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/x509"
	"database/sql"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/testssh"
	"github.com/lklehnert/zentrale/remote"
	"golang.org/x/crypto/ssh"
)

func TestStartupRotatesSSHKeyAfterEveryPoolMemberAcceptsReplacement(t *testing.T) {
	python, err := exec.LookPath("python3")
	if err != nil {
		t.Skip("python3 is required to exercise the authorized_keys update")
	}
	script, err := filepath.Abs("../remote/scripts/ssh_key_rotation.py")
	if err != nil {
		t.Fatal(err)
	}
	legacy, err := ecdsa.GenerateKey(elliptic.P521(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	der, err := x509.MarshalECPrivateKey(legacy)
	if err != nil {
		t.Fatal(err)
	}
	oldPublic, err := remote.PublicKey(der)
	if err != nil {
		t.Fatal(err)
	}
	const keyID = 1
	const options = `restrict,command="allow this command" `
	const comment = " # previous key"
	unrelated := "# Keep this line\r" + oldPublic + " is still in the comment\n"
	path := filepath.Join(t.TempDir(), "rotation.sqlite")
	store, err := datastore.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = store.Close() })
	db, err := sql.Open("sqlite3", path)
	if err != nil {
		t.Fatal(err)
	}
	_, err = db.Exec(`INSERT INTO private_ssh_keys(id,x509_data,purpose,purpose_id) VALUES (?,?,'pool','pool')`, keyID, der)
	_ = db.Close()
	if err != nil {
		t.Fatal(err)
	}
	compatible, err := store.GenerateCompatibleSSHKeyFor("")
	if err != nil {
		t.Fatal(err)
	}

	var rejectHybrid, refuseRetirement atomic.Bool
	rejectHybrid.Store(true)
	refuseRetirement.Store(true)
	rejected := make(chan struct{}, 1)
	pool := domain.Pool{ID: "pool", KeyID: keyID, WorkspaceRoot: "/workspace"}
	var files []string
	for index := range 2 {
		home := t.TempDir()
		if err := os.Mkdir(filepath.Join(home, ".ssh"), 0700); err != nil {
			t.Fatal(err)
		}
		file := filepath.Join(home, ".ssh", "authorized_keys")
		files = append(files, file)
		if err := os.WriteFile(file, []byte(unrelated+options+oldPublic+comment+"\n"), 0600); err != nil {
			t.Fatal(err)
		}
		peer, err := testssh.StartKeyPeer(func(command string, stdin io.Reader, stdout, stderr io.Writer) int {
			input, err := io.ReadAll(stdin)
			if err != nil || !strings.Contains(command, "zentrale: authorized_keys updated") {
				return 1
			}
			if index == 0 && refuseRetirement.Load() && bytes.HasPrefix(input, []byte(`["retire",`)) {
				return 1
			}
			// Run the production editor against the fixture's home directory.
			cmd := exec.Command(python, "-B", "-c", `
import pwd, runpy, sys
from types import SimpleNamespace
pwd.getpwuid = lambda uid: SimpleNamespace(pw_dir=sys.argv[1])
runpy.run_path(sys.argv[2], run_name='__main__')
`, home, script)
			cmd.Stdin, cmd.Stdout, cmd.Stderr = bytes.NewReader(input), stdout, stderr
			if err := cmd.Run(); err != nil {
				return 1
			}
			return 0
		}, func(key ssh.PublicKey) bool {
			if index == 1 && key.Type() == ssh.KeyAlgoMLDSA44Ed25519 && rejectHybrid.Load() {
				select {
				case rejected <- struct{}{}:
				default:
				}
				return false
			}
			data, _ := os.ReadFile(file)
			for line := range bytes.SplitSeq(data, []byte("\n")) {
				entry, _, _, _, err := ssh.ParseAuthorizedKey(line)
				if err == nil && bytes.Equal(entry.Marshal(), key.Marshal()) {
					return true
				}
			}
			return false
		})
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(peer.Close)
		hostKey, err := remote.DecodePublicKey(peer.PublicKey)
		if err != nil {
			t.Fatal(err)
		}
		if err := store.TrustSSHKey(hostKey); err != nil {
			t.Fatal(err)
		}
		pool.Machines = append(pool.Machines, domain.Machine{
			ID: fmt.Sprintf("member-%d", index), Host: peer.Host, Port: peer.Port, User: "fixture", KeyID: keyID,
		})
	}
	if err := store.Save("pool", pool.ID, "", pool); err != nil {
		t.Fatal(err)
	}
	initialRoute, err := (&remote.Connector{Store: store}).SSHRoute("pool/member-0")
	if err != nil {
		t.Fatal(err)
	}
	boot := func(check func(*Engine)) {
		t.Helper()
		engine, err := newTestEngine(store, nil)
		if err != nil {
			t.Fatal(err)
		}
		defer engine.Close()
		check(engine)
	}
	boot(func(*Engine) {
		select {
		case <-rejected:
		case <-time.After(5 * time.Second):
			t.Fatal("startup never attempted the replacement on the second member")
		}
	})
	rotations, err := store.SSHKeyRotations()
	if err != nil || len(rotations) != 1 || rotations[0].OldPublic != "" || !bytes.Equal(rotations[0].Current, der) {
		t.Fatalf("expected legacy key and one staged rotation after a refused login: %d rotations, err=%v", len(rotations), err)
	}
	newPublic, err := remote.PublicKey(rotations[0].Replacement)
	if err != nil || !strings.HasPrefix(newPublic, ssh.KeyAlgoMLDSA44Ed25519+" ") {
		t.Fatalf("staged key was not hybrid: %v", err)
	}
	authorizations := func(file string) string {
		t.Helper()
		data, err := os.ReadFile(file)
		if err != nil {
			t.Fatal(err)
		}
		return string(data)
	}
	newLine := options + newPublic + comment + "\n"
	for _, file := range files {
		if got := authorizations(file); got != unrelated+options+oldPublic+comment+"\n"+newLine {
			t.Fatal("staging changed the old authorization or failed to copy its restrictions")
		}
	}

	if err := store.Close(); err != nil {
		t.Fatal(err)
	}
	store, err = datastore.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	rejectHybrid.Store(false)
	boot(func(*Engine) {
		for deadline := time.Now().Add(5 * time.Second); ; time.Sleep(10 * time.Millisecond) {
			if authorizations(files[1]) == unrelated+newLine {
				break
			}
			if time.Now().After(deadline) {
				t.Fatal("rotation did not resume and retire the old key on the reachable member")
			}
		}
	})
	active, err := store.PrivateKey(keyID)
	if err != nil || !bytes.Equal(active, rotations[0].Replacement) {
		t.Fatal("the pool did not retain its key ID and activate the staged replacement")
	}
	if route, err := (&remote.Connector{Store: store}).SSHRoute("pool/member-0"); err != nil || route != initialRoute {
		t.Fatal("live daemon attachments lost their SSH route during rotation")
	}
	refuseRetirement.Store(false)
	boot(func(*Engine) {
		for deadline := time.Now().Add(5 * time.Second); ; time.Sleep(10 * time.Millisecond) {
			pending, err := store.SSHKeyRotations()
			if err != nil {
				t.Fatal(err)
			}
			if len(pending) == 0 {
				break
			}
			if time.Now().After(deadline) {
				t.Fatal("startup did not finish interrupted retirement")
			}
		}
	})
	if slices.ContainsFunc(files, func(file string) bool { return authorizations(file) != unrelated+newLine }) {
		t.Fatal("old or duplicated authorizations remain after rotation")
	}
	if stillCompatible, err := store.PrivateKey(compatible.ID); err != nil || !bytes.Equal(stillCompatible, compatible.X509Data) {
		t.Fatal("explicit compatibility key was changed")
	}
}
