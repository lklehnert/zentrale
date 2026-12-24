//go:build cgo

package codexproxy

import (
	"bytes"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/http/httputil"
	"net/url"

	"github.com/lklehnert/zentrale/netguard"
	"github.com/lklehnert/zentrale/providers"
)

const codexSearchPath = "/alpha/search"

var guardedResponsesTransport = func() *http.Transport {
	transport := netguard.HTTPClient(false).Transport.(*http.Transport)
	transport.ResponseHeaderTimeout = 0
	return transport
}()

// Codex cannot set per-request routing preferences, or express OpenRouter's
// web_fetch tool. Apply privacy settings even when web tools are disabled.
func responsesHandler(target *url.URL, session Session, token string, transport http.RoundTripper) http.Handler {
	provider := session.Provider
	mode := session.webProvider()
	proxy := &httputil.ReverseProxy{
		Rewrite: func(request *httputil.ProxyRequest) {
			request.SetURL(target)
			request.Out.Header.Del("Authorization")
			request.Out.Header.Del("ChatGPT-Account-Id")
			request.Out.Header.Del("X-Session-Id")
			request.Out.Header.Del("Cookie")
			key := provider.Credential
			if provider.AuthMode == "device" && provider.OAuth != nil {
				key = provider.OAuth.AccessToken
				request.Out.Header.Set("ChatGPT-Account-Id", provider.OAuth.AccountID)
			} else if session.CacheKey != "" {
				request.Out.Header.Set("X-Session-Id", session.CacheKey)
			}
			if key != "" {
				request.Out.Header.Set("Authorization", "Bearer "+key)
			}
			providers.ApplyPrivacyHeaders(provider.Kind, request.Out.Header)
		},
		ModifyResponse: func(response *http.Response) error {
			if response.StatusCode >= 300 && response.StatusCode < 400 {
				return errors.New("refusing provider redirect")
			}
			return nil
		},
		Transport: transport,
	}
	return localResponses(token, session.websocket(), mode == webCodexSearch, func(writer http.ResponseWriter, request *http.Request) {
		// OpenAI and OpenCode pass through unchanged, including WebSocket
		// upgrades, compressed bodies and streamed events.
		if session.reviewRequest(request) || request.URL.Path == codexSearchPath || provider.Kind == "openrouter" || provider.Kind == "litellm" {
			if err := prepareResponsesRequest(request, session, mode == webOpenRouter); err != nil {
				http.Error(writer, "Invalid Responses request", http.StatusBadRequest)
				return
			}
		}
		proxy.ServeHTTP(writer, request)
	})
}

// Codex labels its internal approvals separately from ordinary turns. Never
// change the main model or its effort, including when both use one model.
func (session Session) reviewRequest(r *http.Request) bool {
	return session.ReviewerEffort != "" && r.Method == http.MethodPost && r.URL.Path == "/responses" && r.Header.Get("X-Openai-Subagent") == "guardian"
}

func (session Session) configureReview(fields wireObject) {
	model := session.ReviewerModelID
	if model == "" {
		model = session.Model.ID
	}
	fields["model"] = model
	effort := wireMap(fields["reasoning"])
	if effort == nil {
		effort = wireObject{}
	}
	if session.ReviewerEffort == "default" {
		delete(effort, "effort")
	} else {
		effort["effort"] = session.ReviewerEffort
	}
	fields["reasoning"] = effort
}

func prepareResponsesRequest(request *http.Request, session Session, web bool) error {
	defer request.Body.Close()
	decoder := json.NewDecoder(request.Body)
	decoder.UseNumber()
	var fields wireObject
	if decoder.Decode(&fields) != nil || fields == nil || decoder.Decode(new(any)) != io.EOF {
		return errors.New("invalid request")
	}
	if request.URL.Path == codexSearchPath {
		// Codex includes the user's messages alongside the web commands.
		// Keep the request ID for search references, never forward that history.
		if commands := wireMap(fields["commands"]); len(commands) == 0 {
			return errors.New("missing search commands")
		}
		search := wireObject{"input": []any{}}
		for _, key := range []string{"id", "model", "commands", "settings", "max_output_tokens"} {
			if value, ok := fields[key]; ok {
				search[key] = value
			}
		}
		fields = search
	} else {
		if session.reviewRequest(request) {
			session.configureReview(fields)
		}
		providers.ApplyRetentionPolicy(session.Provider.Kind, fields)
		// Guardian requests omit tools and should retain their review scope.
		if tools := wireArray(fields["tools"]); web && len(tools) > 0 {
			fields["tools"] = append(tools, wireObject{"type": "openrouter:web_search"}, wireObject{"type": "openrouter:web_fetch"})
		}
	}
	data, err := json.Marshal(fields)
	if err != nil {
		return err
	}
	request.Header.Del("Content-Length")
	request.Body = io.NopCloser(bytes.NewReader(data))
	request.ContentLength = int64(len(data))
	return nil
}
