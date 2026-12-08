package providers

import (
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"net/http"
	"strings"
	"time"

	"github.com/gorilla/websocket"
)

var errSocketUnsupported = errors.New("Responses WebSocket is unavailable")

func (client *HTTPClient) responsesTransport(ctx context.Context, request Request, body map[string]any) (map[string]any, error) {
	stream := request.stream(protocolResponses)
	if client.useResponsesSocket(request) {
		data, err := client.sendWithRetry(ctx, "websocket", stream, func(ctx context.Context, activity *providerActivity) attemptResult {
			return client.socketAttempt(ctx, request, body, activity)
		})
		if !errors.Is(err, errSocketUnsupported) {
			return data, err
		}
		client.disableFeature(request, "websocket")
	}
	return client.post(ctx, request.Config, "/responses", body, stream)
}

// Auxiliary completions use one response per connection. Codex manages its
// own continuation state for conversations.
func (client *HTTPClient) socketAttempt(ctx context.Context, request Request, body map[string]any, activity *providerActivity) attemptResult {
	address := strings.TrimRight(request.Config.BaseURL, "/") + "/responses"
	handshake, err := http.NewRequestWithContext(ctx, http.MethodGet, address, nil)
	if err != nil {
		return attemptResult{err: err}
	}
	setOpenAIHeaders(handshake.Header, request.Config, request.CacheKey)
	if request.Config.AuthMode == "device" {
		handshake.Header.Set("OpenAI-Beta", "responses_websockets=2026-02-06")
	}
	handshake.URL.Scheme = strings.Replace(handshake.URL.Scheme, "http", "ws", 1)
	httpClient := client.httpForProvider(request.Config)
	dialer := websocket.Dialer{Proxy: http.ProxyFromEnvironment, HandshakeTimeout: 30 * time.Second, Jar: httpClient.Jar}
	if transport, ok := httpClient.Transport.(*http.Transport); ok {
		if transport.DialTLSContext != nil || transport.DialTLS != nil {
			return attemptResult{err: errSocketUnsupported}
		}
		dialer.Proxy, dialer.NetDialContext = transport.Proxy, transport.DialContext
		dialer.TLSClientConfig = transport.Clone().TLSClientConfig
	}
	if dialer.TLSClientConfig == nil {
		dialer.TLSClientConfig = &tls.Config{}
	}
	dialer.TLSClientConfig.NextProtos = []string{"http/1.1"}
	connection, response, err := dialer.DialContext(ctx, handshake.URL.String(), handshake.Header)
	if err != nil {
		if response == nil {
			return attemptResult{err: err}
		}
		if response.Body != nil {
			defer response.Body.Close()
		}
		failure := providerHTTPFailure(response)
		attempt := attemptResult{err: failure, status: failure.Status, retryAfter: response.Header.Get("Retry-After")}
		if !IsCyberPolicyError(failure) {
			switch failure.Status {
			case 400, 401, 403, 404, 405, 426, 501:
				attempt.err = errSocketUnsupported
			}
		}
		return attempt
	}
	defer connection.Close()
	stop := context.AfterFunc(ctx, func() { _ = connection.Close() })
	defer stop()
	activity.touch()
	connection.SetReadLimit(maximumJSONResponseBytes)

	event := map[string]any{"type": "response.create"}
	for key, value := range body {
		if key != "stream" {
			event[key] = value
		}
	}
	if request.Config.AuthMode != "device" {
		event["stream_id"] = "main"
	}
	encoded, err := json.Marshal(event)
	attempt := attemptResult{status: http.StatusSwitchingProtocols, bytes: len(encoded)}
	if err != nil {
		attempt.err = err
		return attempt
	}
	if err := connection.WriteMessage(websocket.TextMessage, encoded); err != nil {
		attempt.err = errStreamInterrupted
		return attempt
	}
	attempt.data, attempt.err = readResponsesSocket(connection, activity)
	return attempt
}

func readResponsesSocket(connection *websocket.Conn, activity *providerActivity) (map[string]any, error) {
	var stream responsesStream
	var readBytes int
	for {
		_, encoded, err := connection.ReadMessage()
		if err != nil {
			return nil, errStreamInterrupted
		}
		activity.touch()
		readBytes += len(encoded)
		if readBytes > 32*1024*1024 {
			return nil, errors.New("provider WebSocket response too large")
		}
		var event map[string]any
		if json.Unmarshal(encoded, &event) != nil || event == nil {
			return nil, errors.New("invalid Responses WebSocket event")
		}
		if event["type"] == "message" {
			if wrapped, ok := event["message"].(map[string]any); ok {
				event = wrapped
			}
		}
		if event["error"] != nil || event["type"] == "error" {
			failure := responseFailure(event)
			if !IsCyberPolicyError(failure) && (failure.Code == "unsupported_transport" || failure.Code == "websocket_not_supported") {
				return nil, errSocketUnsupported
			}
			return nil, failure
		}
		done, failure := stream.consume(event)
		if failure != nil {
			return asObject(event["response"]), failure
		}
		if done {
			return stream.result()
		}
	}
}
