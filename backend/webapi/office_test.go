package webapi

import (
	"bytes"
	"compress/gzip"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"

	"github.com/labstack/echo/v4"
)

func TestCompactOfficeAssets(t *testing.T) {
	root := t.TempDir()
	const version = "1234567890abcdef1234"
	dir := filepath.Join(root, "office", version)
	if err := os.MkdirAll(dir, 0700); err != nil {
		t.Fatal(err)
	}
	var buf bytes.Buffer
	w := gzip.NewWriter(&buf)
	payload := []byte("wasm test content")
	if _, err := w.Write(payload); err != nil {
		t.Fatal(err)
	}
	if err := w.Close(); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "example.wasm.gz"), buf.Bytes(), 0600); err != nil {
		t.Fatal(err)
	}
	e := echo.New()
	server := &Server{Frontend: root}
	e.GET("/office/*", server.officeAsset)
	for _, encoding := range []string{"gzip", "gzip;q=0", "identity", ""} {
		req := httptest.NewRequest("GET", "/office/"+version+"/example.wasm", nil)
		req.Header.Set("Accept-Encoding", encoding)
		response := httptest.NewRecorder()
		e.ServeHTTP(response, req)
		expected := payload
		if encoding == "gzip" {
			expected = buf.Bytes()
		}
		if response.Code != 200 || response.Header().Get("Content-Type") != "application/wasm" || !bytes.Equal(response.Body.Bytes(), expected) || (response.Header().Get("Content-Encoding") == "gzip") != (encoding == "gzip") {
			t.Errorf("%q: %v %v", encoding, response.Code, response.Header())
		}
	}
}
