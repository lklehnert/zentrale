package webapi

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/url"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/codextest"
	"github.com/lklehnert/zentrale/providers"
)

type sideProvider func(context.Context, providers.Request) (providers.Result, error)

func (provider sideProvider) Complete(ctx context.Context, request providers.Request) (providers.Result, error) {
	return provider(ctx, request)
}

func sideFixture(t *testing.T, provider providers.Client) (*apiFixture, http.Header) {
	t.Helper()
	base := codextest.Responses(t, provider)
	fixture := newAPIFixture(t)
	requireData(t, fixture.query(t, `mutation{setup(password:"correct test password",commitIdentity:{name:"Test",email:"test@example.org"})}`, nil))

	resources := []struct {
		kind, id, parent string
		value            any
	}{
		{"provider", "side-provider", "", domain.Provider{ID: "side-provider", Kind: "openai", BaseURL: base}},
		{"model", "side-provider:model", "side-provider", domain.LanguageModel{ID: "model", ProviderID: "side-provider", ContextWindow: 128000}},
		{"project", "side-project", "", domain.Project{ID: "side-project"}},
		{"agent", "side-main", "side-project", domain.Agent{ID: "side-main", ProjectID: "side-project", Role: "main", ProviderID: "side-provider", ModelID: "model"}},
	}
	for _, resource := range resources {
		if err := fixture.engine.Store.Save(resource.kind, resource.id, resource.parent, resource.value); err != nil {
			t.Fatal(err)
		}
	}

	address, err := url.Parse(fixture.server.URL)
	if err != nil {
		t.Fatal(err)
	}
	request, _ := http.NewRequest(http.MethodGet, fixture.server.URL, nil)
	for _, cookie := range fixture.client.Jar.Cookies(address) {
		request.AddCookie(cookie)
	}
	request.Header.Set("Origin", fixture.server.URL)
	return fixture, request.Header
}

func openSideSocket(t *testing.T, fixture *apiFixture, headers http.Header) *websocket.Conn {
	t.Helper()
	address := strings.Replace(fixture.server.URL, "http", "ws", 1) + "/side/side-main"
	connection, response, err := websocket.DefaultDialer.Dial(address, headers)
	if err != nil {
		t.Fatalf("side handshake: %v, response=%v", err, response)
	}
	t.Cleanup(func() { _ = connection.Close() })
	_ = connection.SetReadDeadline(time.Now().Add(10 * time.Second))

	var ready map[string]any
	if err := connection.ReadJSON(&ready); err != nil || ready["type"] != "ready" || ready["readOnly"] != true {
		t.Fatal("missing read-only ready frame", ready, err)
	}
	return connection
}

func TestSideSocketAnswersWithoutStartingMainWork(t *testing.T) {
	fixture, headers := sideFixture(t, echoProvider{})
	connection := openSideSocket(t, fixture, headers)
	if err := connection.WriteJSON(sideQuestion{Type: "question", ID: "q1", Text: "What is the current state?"}); err != nil {
		t.Fatal(err)
	}

	var answer map[string]any
	if err := connection.ReadJSON(&answer); err != nil || answer["type"] != "done" || !strings.Contains(answer["text"].(string), "current state") {
		t.Fatal("side answer", answer, err)
	}
	rows, err := fixture.engine.Store.RecentMessages("side-main", 10)
	if err != nil || len(rows) != 0 {
		t.Fatal("side polluted main history", rows, err)
	}

	response, err := fixture.client.Head(fixture.server.URL + "/side/side-main")
	if err != nil || response.StatusCode != http.StatusNoContent {
		t.Fatal("status probe performed agent work", response, err)
	}
	response.Body.Close()
	response, err = fixture.client.Head(fixture.server.URL + "/side/nonexistent")
	if err != nil || response.StatusCode != http.StatusNotFound {
		t.Fatal("status probe exposed an unavailable conversation", response, err)
	}
	response.Body.Close()
}

func TestAttachedSideSocketExposesOnlyItsCompletedExchanges(t *testing.T) {
	fixture, headers := sideFixture(t, echoProvider{})
	response, err := fixture.client.Get(fixture.server.URL + "/side/side-main?thread=new")
	if err != nil {
		t.Fatal(err)
	}
	response.Body.Close()
	if response.StatusCode != http.StatusUpgradeRequired {
		t.Fatal("an ordinary HTTP request was admitted to create an attached thread", response.StatusCode)
	}
	incomplete, err := http.NewRequest(http.MethodGet, fixture.server.URL+"/side/side-main?thread=new", nil)
	if err != nil {
		t.Fatal(err)
	}
	incomplete.Header.Set("Connection", "Upgrade")
	incomplete.Header.Set("Upgrade", "websocket")
	incomplete.Header.Set("Sec-WebSocket-Version", "13")
	response, err = fixture.client.Do(incomplete)
	if err != nil {
		t.Fatal(err)
	}
	response.Body.Close()
	if response.StatusCode != http.StatusBadRequest {
		t.Fatal("incomplete handshake was accepted", response.StatusCode)
	}
	address := strings.Replace(fixture.server.URL, "http", "ws", 1) + "/side/side-main?thread=new"
	connection, _, err := websocket.DefaultDialer.Dial(address, headers)
	if err != nil {
		t.Fatal(err)
	}
	defer connection.Close()
	_ = connection.SetReadDeadline(time.Now().Add(10 * time.Second))
	var ready struct {
		Type     string
		ThreadID string
	}
	if err := connection.ReadJSON(&ready); err != nil || ready.Type != "ready" || ready.ThreadID == "" {
		t.Fatal("missing attached side thread ID", ready, err)
	}
	if err := connection.WriteJSON(sideQuestion{Type: "question", ID: "first", Text: "What is the current status?"}); err != nil {
		t.Fatal(err)
	}
	var answer struct {
		Type, Text string
	}
	if err := connection.ReadJSON(&answer); err != nil || answer.Type != "done" || !strings.Contains(answer.Text, "current status") {
		t.Fatal("attached side answer", answer, err)
	}

	for _, path := range []string{"/side/side-main/threads", "/side/side-main/threads/" + ready.ThreadID} {
		req, err := http.NewRequest(http.MethodGet, fixture.server.URL+path, nil)
		if err != nil {
			t.Fatal(err)
		}
		req.Header.Set("Origin", fixture.server.URL)
		response, err := fixture.client.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		var rows []map[string]any
		readErr := json.NewDecoder(response.Body).Decode(&rows)
		response.Body.Close()
		if response.StatusCode != http.StatusOK || readErr != nil || len(rows) != 1 {
			t.Fatal("unreadable side metadata or exchange", response.StatusCode, rows, readErr)
		}
	}
	messages, err := fixture.engine.Store.RecentMessages("side-main", 10)
	if err != nil || len(messages) != 0 {
		t.Fatal("attached thread contains a message in the main transcript", messages, err)
	}
}

func TestSideSocketDisconnectCancelsInFlightInference(t *testing.T) {
	started, canceled := make(chan struct{}), make(chan struct{})
	fixture, headers := sideFixture(t, sideProvider(func(ctx context.Context, _ providers.Request) (providers.Result, error) {
		close(started)
		<-ctx.Done()
		close(canceled)
		return providers.Result{}, ctx.Err()
	}))
	connection := openSideSocket(t, fixture, headers)
	if err := connection.WriteJSON(sideQuestion{Type: "question", ID: "q1", Text: "Explain status"}); err != nil {
		t.Fatal(err)
	}
	select {
	case <-started:
	case <-time.After(5 * time.Second):
		t.Fatal("inference not started")
	}

	connection.Close()
	select {
	case <-canceled:
	case <-time.After(5 * time.Second):
		t.Fatal("side inference survived socket loss")
	}
}

func TestSideSocketCancelsOneAnswerAndAcceptsAnother(t *testing.T) {
	started := make(chan struct{})
	fixture, headers := sideFixture(t, sideProvider(func(ctx context.Context, request providers.Request) (providers.Result, error) {
		if request.Messages[len(request.Messages)-1].Content == "First question" {
			close(started)
			<-ctx.Done()
			return providers.Result{}, ctx.Err()
		}
		for _, message := range request.Messages {
			if strings.Contains(message.Content, "First question") {
				t.Error("canceled question survived in the side prompt")
			}
		}
		return providers.Result{Text: "Second answer."}, nil
	}))
	conn := openSideSocket(t, fixture, headers)
	send := func(question sideQuestion) {
		t.Helper()
		if err := conn.WriteJSON(question); err != nil {
			t.Fatal(err)
		}
	}
	read := func(wantType, wantID string) {
		t.Helper()
		var response map[string]any
		if err := conn.ReadJSON(&response); err != nil || response["type"] != wantType || response["id"] != wantID {
			t.Fatal(response, err)
		}
	}
	send(sideQuestion{Type: "question", ID: "first", Text: "First question"})
	select {
	case <-started:
	case <-time.After(5 * time.Second):
		t.Fatal("side question did not start")
	}
	send(sideQuestion{Type: "cancel", ID: "first"})
	read("error", "first")
	send(sideQuestion{Type: "question", ID: "second", Text: "Second question"})
	read("done", "second")
}

func TestSideSocketRequiresSessionAndOriginAndClosesOnRevocation(t *testing.T) {
	fixture, headers := sideFixture(t, echoProvider{})
	address := strings.Replace(fixture.server.URL, "http", "ws", 1) + "/side/side-main"
	for _, test := range []struct {
		headers http.Header
		status  int
	}{
		{nil, http.StatusUnauthorized},
		{http.Header{"Cookie": headers.Values("Cookie"), "Origin": {"https://unrelated.example"}}, http.StatusForbidden},
	} {
		connection, response, err := websocket.DefaultDialer.Dial(address, test.headers)
		if connection != nil {
			connection.Close()
		}
		if err == nil || response == nil || response.StatusCode != test.status {
			t.Fatal("side boundary rejected incorrectly", response, err)
		}
		if response != nil {
			response.Body.Close()
		}
	}

	connection := openSideSocket(t, fixture, headers)
	requireData(t, fixture.query(t, `mutation{logout}`, nil))
	for {
		_, _, err := connection.ReadMessage()
		if err == nil {
			continue
		}
		var closed *websocket.CloseError
		if !errors.As(err, &closed) || closed.Code != sessionExpired {
			t.Fatalf("revoked side looked like a network failure: %v", err)
		}
		break
	}
}
