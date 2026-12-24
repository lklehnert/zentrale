package webapi

import (
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestPWAEntryFilesAreServedWithoutSPAFallback(t *testing.T) {
	root := t.TempDir()
	if err := os.Mkdir(filepath.Join(root, "app"), 0700); err != nil {
		t.Fatal(err)
	}
	for name, content := range map[string]string{
		"index.html":               "<title>Zentrale</title>",
		"app/index.html":           "<title>GPUI</title>",
		"app/zentrale_web_bg.wasm": "\x00asm",
		"manifest.webmanifest":     `{"name":"Zentrale"}`,
		"pwa-sw.js":                "self.addEventListener('fetch', () => {})",
	} {
		if err := os.WriteFile(filepath.Join(root, name), []byte(content), 0600); err != nil {
			t.Fatal(err)
		}
	}

	handler, err := (&Server{Frontend: root}).Handler()
	if err != nil {
		t.Fatal(err)
	}

	get := func(path string) *httptest.ResponseRecorder {
		response := httptest.NewRecorder()
		handler.ServeHTTP(response, httptest.NewRequest(http.MethodGet, path, nil))
		return response
	}

	for path, mimeType := range map[string]string{
		"/manifest.webmanifest":     "application/manifest+json",
		"/pwa-sw.js":                "text/javascript",
		"/app/zentrale_web_bg.wasm": "application/wasm",
	} {
		response := get(path)
		if response.Code != http.StatusOK || !strings.HasPrefix(response.Header().Get("Content-Type"), mimeType) ||
			response.Header().Get("Cache-Control") != "no-cache" {
			t.Fatalf("%s: HTTP %d, headers %v", path, response.Code, response.Header())
		}

		if err := os.Remove(filepath.Join(root, path)); err != nil {
			t.Fatal(err)
		}
		if missing := get(path); missing.Code != http.StatusNotFound {
			t.Fatalf("missing %s returned status %d", path, missing.Code)
		}
	}

	for _, path := range []string{"/", "/index.html", "/app/"} {
		if shell := get(path); shell.Code != http.StatusOK || shell.Body.String() != "<title>GPUI</title>" ||
			!strings.Contains(shell.Header().Get("Content-Security-Policy"), "'wasm-unsafe-eval'") {
			t.Fatalf("unexpected GPUI shell: %d %v %q", shell.Code, shell.Header(), shell.Body.String())
		}
	}
	for _, path := range []string{"/app", "/app/index.html"} {
		if redirect := get(path); redirect.Code != http.StatusTemporaryRedirect || redirect.Header().Get("Location") != "/app/" {
			t.Fatalf("missing canonical redirect for %s", path)
		}
	}
	outside := filepath.Join(t.TempDir(), "outside.js")
	if err := os.WriteFile(outside, []byte("outside"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(root, "app", "escape.js")); err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{"/app/escape.js", "/app/%2e%2e/index.html", "/app/%00.js", "/office/../index.html"} {
		if got := get(path); got.Code != http.StatusNotFound {
			t.Errorf("unexpected response for %s: %d", path, got.Code)
		}
	}
	if missing := get("/icons/missing.png"); missing.Code != http.StatusNotFound {
		t.Fatalf("missing icon returned status %d", missing.Code)
	}
	for _, path := range []string{"/classic/", "/projects/example"} {
		index := get(path)
		if index.Code != http.StatusOK || index.Body.String() != "<title>Zentrale</title>" ||
			index.Header().Get("Cache-Control") != "no-cache" {
			t.Fatalf("%s app shell: HTTP %d, headers %v, body %q", path, index.Code, index.Header(), index.Body.String())
		}
	}
	if missing := get("/assets/missing.js"); missing.Code != http.StatusNotFound {
		t.Fatalf("missing module returned status %d", missing.Code)
	}
}
