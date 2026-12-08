package codexproxy

import (
	"bytes"
	"crypto/subtle"
	"encoding/json"
	"io"
	"net"
	"net/http"
	"net/http/httputil"
	"net/url"
	"time"

	"github.com/lklehnert/zentrale/netguard"
)

var openRouterWebTransport = func() *http.Transport {
	transport := netguard.HTTPClient(false).Transport.(*http.Transport)
	transport.ResponseHeaderTimeout = 0 // The Codex request controls the streaming deadline.
	return transport
}()

// Codex's Responses tool schema cannot express OpenRouter's web_fetch tool.
// Add the provider's tools to the existing request and stream the reply back.
func startOpenRouterWebEndpoint(key string) (string, func(), error) {
	target, err := url.Parse(openRouterURL)
	if err != nil {
		return "", nil, err
	}
	listener, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		return "", nil, err
	}
	server := &http.Server{
		Handler:           openRouterWebHandler(target, key, openRouterWebTransport),
		ReadHeaderTimeout: 5 * time.Second,
	}
	go func() { _ = server.Serve(listener) }()
	return "http://" + listener.Addr().String(), func() { _ = server.Close() }, nil
}

func openRouterWebHandler(target *url.URL, key string, transport http.RoundTripper) http.Handler {
	authorization := []byte("Bearer " + key)
	proxy := &httputil.ReverseProxy{
		Rewrite:   func(request *httputil.ProxyRequest) { request.SetURL(target) },
		Transport: transport,
	}
	return http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
		if key == "" || subtle.ConstantTimeCompare([]byte(request.Header.Get("Authorization")), authorization) != 1 {
			http.Error(writer, "Unauthorized", http.StatusUnauthorized)
			return
		}
		if request.Method == http.MethodPost && request.URL.Path == "/responses" {
			request.Body = http.MaxBytesReader(writer, request.Body, 128<<20)
			if err := addOpenRouterWebTools(request); err != nil {
				http.Error(writer, "Invalid Responses request", http.StatusBadRequest)
				return
			}
		}
		proxy.ServeHTTP(writer, request)
	})
}

func addOpenRouterWebTools(request *http.Request) error {
	original, err := io.ReadAll(request.Body)
	_ = request.Body.Close()
	if err != nil {
		return err
	}
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(original, &fields); err != nil {
		return err
	}
	// Guardian requests omit tools and should retain their review scope.
	if raw := fields["tools"]; len(raw) != 0 {
		var tools []json.RawMessage
		if err := json.Unmarshal(raw, &tools); err != nil {
			return err
		}
		if len(tools) > 0 {
			tools = append(tools, json.RawMessage(`{"type":"openrouter:web_search"}`), json.RawMessage(`{"type":"openrouter:web_fetch"}`))
			fields["tools"], err = json.Marshal(tools)
			if err != nil {
				return err
			}
			original, err = json.Marshal(fields)
			if err != nil {
				return err
			}
			request.Header.Del("Content-Length")
		}
	}
	request.Body = io.NopCloser(bytes.NewReader(original))
	request.ContentLength = int64(len(original))
	return nil
}
