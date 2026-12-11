package mailbox

import (
	"bufio"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"strings"
	"testing"
	"time"

	"github.com/yosida95/uritemplate/v3"
)

func TestMailIMAPFetchesByUIDWithoutSettingSeen(t *testing.T) {
	raw := "From: alice@example.org\r\n\r\nhello\r\n"
	server, client := net.Pipe()
	defer server.Close()
	defer client.Close()
	_ = client.SetDeadline(time.Now().Add(5 * time.Second))
	_ = server.SetDeadline(time.Now().Add(5 * time.Second))
	wire := make(chan error, 1)
	go func() {
		wire <- mailScript(server, "* OK fixture\r\n", [][2]string{
			{`Z1 LOGIN "mail" "secret"`, "Z1 OK logged in\r\n"},
			{`Z2 EXAMINE "INBOX"`, "* OK [UIDVALIDITY 17] valid\r\nZ2 OK [READ-ONLY] selected\r\n"},
			{"Z3 UID SEARCH ALL", "* SEARCH 20 21\r\nZ3 OK searched\r\n"},
			{fmt.Sprintf("Z4 UID FETCH 21 (UID BODY.PEEK[]<0.%d>)", maxMessageBytes+1),
				fmt.Sprintf("* 2 FETCH (BODY[]<0> {%d}\r\n%s UID 21)\r\nZ4 OK fetched\r\n", len(raw), raw)},
		})
	}()
	visited := []string{}
	err := scanIMAP(client, Config{Username: "mail", Password: "secret"}, func(id string, read func() ([]byte, error)) (bool, error) {
		visited = append(visited, id)
		if id == "17:20" {
			return true, nil
		}
		data, err := read()
		if string(data) != raw {
			t.Errorf("unexpected message: %q", data)
		}
		return false, err
	})
	if err != nil || strings.Join(visited, ",") != "17:20,17:21" {
		t.Fatalf("IMAP scan = %v, %v", visited, err)
	}
	if err := <-wire; err != nil {
		t.Fatal(err)
	}
}

func TestMailPOPUsesUIDLAndDotUnstuffing(t *testing.T) {
	server, client := net.Pipe()
	defer server.Close()
	defer client.Close()
	_ = client.SetDeadline(time.Now().Add(5 * time.Second))
	_ = server.SetDeadline(time.Now().Add(5 * time.Second))
	wire := make(chan error, 1)
	go func() {
		wire <- mailScript(server, "+OK fixture\r\n", [][2]string{
			{"USER mail", "+OK\r\n"}, {"PASS secret", "+OK\r\n"},
			{"UIDL", "+OK two messages\r\n1 previous\r\n2 current\r\n.\r\n"},
			{"LIST 2", "+OK 2 32\r\n"}, {"RETR 2", "+OK 32 octets\r\nSubject: Hello\r\n\r\n..hello\r\n.\r\n"},
			{"QUIT", "+OK\r\n"},
		})
	}()
	visited := []string{}
	err := scanPOP(client, Config{Username: "mail", Password: "secret"}, func(id string, read func() ([]byte, error)) (bool, error) {
		visited = append(visited, id)
		if id != "current" {
			return true, nil
		}
		data, err := read()
		if string(data) != "Subject: Hello\n\n.hello\n" {
			t.Errorf("unexpected message: %q", data)
		}
		return true, err
	})
	if err != nil || strings.Join(visited, ",") != "previous,current" {
		t.Fatalf("POP3 scan = %v, %v", visited, err)
	}
	if err := <-wire; err != nil {
		t.Fatal(err)
	}
}

func mailScript(conn net.Conn, greeting string, steps [][2]string) error {
	if _, err := io.WriteString(conn, greeting); err != nil {
		return err
	}
	reader := bufio.NewReader(conn)
	for _, step := range steps {
		line, err := wireLine(reader)
		if err != nil {
			return err
		}
		if line != step[0] {
			return fmt.Errorf("command %q, want %q", line, step[0])
		}
		if _, err := io.WriteString(conn, step[1]); err != nil {
			return err
		}
	}
	return nil
}

type jmapTestTransport func(*http.Request) (*http.Response, error)

func (f jmapTestTransport) RoundTrip(req *http.Request) (*http.Response, error) { return f(req) }

func TestMailJMAPDownloadsOriginalAndKeepsCredentialsOnOrigin(t *testing.T) {
	origin, _ := url.Parse("https://mail.example.org/session")
	api, _ := url.Parse("https://mail.example.org/api")
	requests := 0
	client := jmapClient{origin: origin, api: api, account: "ac1", config: Config{Password: "secret"},
		download: uritemplate.MustNew("https://mail.example.org/download/{accountId}/{blobId}/{name}{?type}"),
		client: &http.Client{Transport: jmapTestTransport(func(req *http.Request) (*http.Response, error) {
			requests++
			if req.Header.Get("Authorization") != "Bearer secret" {
				t.Error("bearer token missing")
			}
			body := "From: alice@example.org\r\n\r\nhello"
			switch req.Method {
			case http.MethodPost:
				var request struct{ MethodCalls [][]json.RawMessage }
				if err := json.NewDecoder(req.Body).Decode(&request); err != nil || len(request.MethodCalls) != 1 || string(request.MethodCalls[0][0]) != `"Email/get"` {
					t.Errorf("unexpected JMAP request: %+v, %v", request, err)
				}
				body = `{"methodResponses":[["Email/get",{"list":[{"id":"em1","blobId":"bl1","size":37}]},"0"]]}`
			case http.MethodGet:
				if req.URL.Path != "/download/ac1/bl1/message.eml" || req.URL.Query().Get("type") != "message/rfc822" {
					t.Errorf("unexpected blob URL: %v", req.URL)
				}
			}
			return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(body))}, nil
		})},
	}
	data, err := client.email(t.Context(), "em1")
	if err != nil || !strings.HasSuffix(string(data), "hello") || requests != 2 {
		t.Fatalf("unexpected result %q, %v, %d requests", data, err, requests)
	}
	client.download = uritemplate.MustNew("https://other.example.org/{accountId}/{blobId}/{name}")
	if _, err := client.email(t.Context(), "em1"); err == nil || requests != 3 {
		t.Fatalf("JMAP download accessed an untrusted origin: %v, %d requests", err, requests)
	}
}
