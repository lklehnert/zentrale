package webapi

import (
	"bytes"
	"io"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/testssh"
	"github.com/lklehnert/zentrale/remote"
)

func TestChatFileRequiresCurrentOwnerAndPlacement(t *testing.T) {
	admin, user, owner := settingsAccounts(t)
	if _, err := admin.engine.SaveShortChatSettings(agent.ShortChatSettings{VMTarget: "local"}); err != nil {
		t.Fatal(err)
	}
	saveBootstrapResource(t, admin, "agent", "file-chat", "", map[string]any{"role": "main", "chatOwnerId": owner})
	get := func(client *http.Client, extra, site string, want int) {
		t.Helper()
		req, err := http.NewRequest("GET", admin.server.URL+"/workspace-file/chat/file-chat?path="+extra, nil)
		if err != nil {
			t.Fatal(err)
		}
		req.Header.Set("Sec-Fetch-Site", site)
		resp, err := client.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		resp.Body.Close()
		if resp.StatusCode != want || resp.Header.Get("Cache-Control") != "private, no-store" {
			t.Errorf("%s %s returned %d want %d", site, extra, resp.StatusCode, want)
		}
	}
	get(http.DefaultClient, "report.md", "same-origin", 401)
	get(user.client, "report.md", "cross-site", 403)
	get(user.client, "report.md&agent=other", "same-origin", 400)
	get(admin.client, "report.md&agent=other", "same-origin", 404)
	get(user.client, "%2E%2E%2Freport.md", "same-origin", 404)
	get(user.client, "report.md&preview=text", "same-origin", 404)
	if owners, err := admin.engine.Store.ShortChatVMOwners(); err != nil || len(owners) > 0 {
		t.Fatal("preview touched VM placements", owners, err)
	}
}

func TestWorkspaceFileStreamsOnlyProjectFiles(t *testing.T) {
	fixture := newAPIFixture(t)
	peer, err := testssh.StartWithCommandHandler(func(command string, _ io.Reader, stdout, stderr io.Writer) int {
		if !strings.Contains(command, "Stream a regular project file") {
			return 1
		}
		process := exec.Command("/bin/sh", "-c", command)
		process.Stdout, process.Stderr = stdout, stderr
		if err := process.Run(); err != nil {
			return 1
		}
		return 0
	})
	if err != nil {
		t.Fatal(err)
	}
	defer peer.Close()
	root := t.TempDir()
	workspace := filepath.Join(root, "workspace")
	if err := os.Mkdir(workspace, 0o700); err != nil {
		t.Fatal(err)
	}
	pdf := []byte("%PDF-1.7\n\x00\xff test bytes")
	svg := []byte(`<svg xmlns="http://www.w3.org/2000/svg" width="80" height="30"/>`)
	for name, data := range map[string][]byte{
		"workspace/Exposé #1.pdf": pdf,
		"workspace/diagram.svg":   svg,
		"workspace/large.txt":     make([]byte, (2<<20)+1),
		"workspace/large.x83":     make([]byte, (20<<20)+1),
		"secret":                  []byte("private"),
	} {
		if err := os.WriteFile(filepath.Join(root, name), data, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.Symlink(root, filepath.Join(workspace, "outside")); err != nil {
		t.Fatal(err)
	}
	store := fixture.engine.Store
	key, err := store.GenerateSSHKey()
	if err != nil {
		t.Fatal(err)
	}
	public, err := remote.DecodePublicKey(peer.PublicKey)
	if err != nil {
		t.Fatal(err)
	}
	if err := store.TrustSSHKey(public); err != nil {
		t.Fatal(err)
	}
	machine := domain.Machine{ID: "file-host", Host: peer.Host, Port: peer.Port, User: "test", KeyID: key.ID}
	project := domain.Project{ID: "project", MachineIDs: []string{machine.ID}, Directory: workspace}
	record := domain.Agent{ID: "agent", ProjectID: project.ID, MachineID: machine.ID, Role: "main"}
	if err := store.Save("machine", machine.ID, "", machine); err != nil {
		t.Fatal(err)
	}
	if err := store.Save("project", project.ID, "", project); err != nil {
		t.Fatal(err)
	}
	if err := store.Save("agent", record.ID, project.ID, record); err != nil {
		t.Fatal(err)
	}
	connection, err := fixture.engine.Remote.Connector.Dial(t.Context(), machine.ID)
	if err != nil {
		t.Fatal(err)
	}
	scratch := connection.ProjectTemporaryDirectory(project.ID)
	connection.Close()
	if err := os.Mkdir(scratch, 0o700); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(scratch) })
	if err := os.WriteFile(filepath.Join(scratch, "report.md"), []byte("# Scratch report"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(root, "secret"), filepath.Join(scratch, "outside.md")); err != nil {
		t.Fatal(err)
	}
	get := func(projectID, filename, preview string, status int) (http.Header, []byte) {
		t.Helper()
		query := url.Values{"agent": {record.ID}, "path": {filename}, "preview": {preview}}
		response, err := fixture.client.Get(fixture.server.URL + "/workspace-file/" + projectID + "?" + query.Encode())
		if err != nil {
			t.Fatal(err)
		}
		defer response.Body.Close()
		data, err := io.ReadAll(response.Body)
		if err != nil || response.StatusCode != status {
			t.Fatalf("%s: status %d, expected %d, error %v", filename, response.StatusCode, status, err)
		}
		return response.Header, data
	}
	get(project.ID, "Exposé #1.pdf", "pdf", http.StatusUnauthorized)
	requireData(t, fixture.query(t, `mutation{setup(password:"correct test password",commitIdentity:{name:"Test",email:"test@example.test"})}`, nil))
	for _, prefix := range []string{"", remote.ManagedGuestWorkspace + "/"} {
		headers, data := get(project.ID, prefix+"Exposé #1.pdf", "pdf", http.StatusOK)
		if !bytes.Equal(data, pdf) || headers.Get("Content-Type") != "application/octet-stream" || !strings.HasPrefix(headers.Get("Content-Disposition"), "attachment;") {
			t.Fatalf("file response: %v %q", headers, data)
		}
	}
	get(project.ID, "../secret", "", http.StatusNotFound)
	get(project.ID, "outside/secret", "", http.StatusNotFound)
	get(project.ID, "large.txt", "text", http.StatusRequestEntityTooLarge)
	get(project.ID, "large.txt", "gaeb", http.StatusOK)
	get(project.ID, "large.x83", "gaeb", http.StatusRequestEntityTooLarge)
	imageHeaders, image := get(project.ID, "diagram.svg", "image", http.StatusOK)
	if !bytes.Equal(image, svg) || imageHeaders.Get("Content-Type") != "image/svg+xml" ||
		!strings.HasPrefix(imageHeaders.Get("Content-Disposition"), "attachment;") ||
		imageHeaders.Get("Content-Security-Policy") != "sandbox; default-src 'none'" {
		t.Fatalf("image response: %v %q", imageHeaders, image)
	}
	scratchLink := remote.ManagedGuestTemporaryDirectory + "/"
	headers, data := get(project.ID, scratchLink+"report.md", "text", http.StatusOK)
	if string(data) != "# Scratch report" || !strings.Contains(headers.Get("Content-Disposition"), "report.md") {
		t.Fatalf("scratch file response: %v %q", headers, data)
	}
	get(project.ID, "report.md", "text", http.StatusNotFound)
	get(project.ID, scratchLink+"outside.md", "text", http.StatusNotFound)
	get(project.ID, scratchLink+"../secret", "", http.StatusNotFound)
	get(project.ID, "/tmp/"+filepath.Base(scratch)+"/report.md", "", http.StatusNotFound)
	get("other", scratchLink+"report.md", "", http.StatusNotFound)
	get("other", "Exposé #1.pdf", "", http.StatusNotFound)
}
