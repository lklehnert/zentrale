package fileshare

import (
	"encoding/binary"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"testing"
	"time"
)

func TestShareVPNIsolation(t *testing.T) {
	socket := filepath.Join(t.TempDir(), "direct.sock")
	t.Setenv("ZENTRALE_SHARE_SOCKET", socket)
	listener, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	backend := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { io.WriteString(w, "tunnel") }))
	defer backend.Close()
	direct, err := New(Config{Protocol: ProtocolWebDAV, Endpoint: backend.URL, Root: "/", BypassVPN: true})
	if err != nil {
		t.Fatal(err)
	}
	normal, err := New(Config{Protocol: ProtocolWebDAV, Endpoint: backend.URL, Root: "/"})
	if err != nil {
		t.Fatal(err)
	}
	go func() {
		for {
			c, err := listener.Accept()
			if err != nil {
				return
			}
			c.SetDeadline(time.Now().Add(3 * time.Second))
			var length uint16
			binary.Read(c, binary.BigEndian, &length)
			addr := make([]byte, length)
			io.ReadFull(c, addr)
			if string(addr) == backend.Listener.Addr().String() {
				c.Write([]byte{1})
				request := make([]byte, 1024)
				c.Read(request)
				io.WriteString(c, "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\ndirect")
			} else if string(addr) == "files.lan:445" {
				c.Write([]byte{1, 42})
			}
			c.Close()
		}
	}()
	for _, s := range []*Share{normal, direct, normal} {
		resp, err := s.httpClient().Get(backend.URL)
		if err != nil {
			t.Fatal(err)
		}
		body, err := io.ReadAll(resp.Body)
		resp.Body.Close()
		want := "tunnel"
		if s == direct {
			want = "direct"
		}
		if err != nil || string(body) != want {
			t.Fatal(err, string(body))
		}
	}
	conn, closeConn, err := direct.dialTCP(t.Context(), "files.lan:445")
	if err != nil {
		t.Fatal(err)
	}
	defer closeConn()
	if data, err := io.ReadAll(conn); err != nil || string(data) != "*" {
		t.Fatal(data, err)
	}
	listener.Close()
	if response, err := direct.httpClient().Get(backend.URL); err == nil {
		response.Body.Close()
		t.Fatal("unexpected fallback")
	}
}
