// Package providers translates a small, provider-independent inference interface.
// No provider gets direct access to the filesystem, network tools or credentials.
package providers

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/hosted"
	"github.com/lklehnert/zentrale/netguard"
)

type Tool struct {
	Name        string         `json:"name"`
	Description string         `json:"description"`
	Schema      map[string]any `json:"inputSchema"`
}

type Call struct {
	ID        string
	Name      string
	Arguments map[string]any
}

type Result struct {
	TraceID            string
	Purpose            string
	Text               string
	Calls              []Call // Scripted Codex fixtures can return tool calls.
	UnexpectedToolCall bool
	Truncated          bool
	Refused            bool

	InputTokens          int
	OutputTokens         int
	CachedTokens         int
	CacheWriteTokens     int
	CacheWriteLongTokens int

	CacheReadKnown  bool
	CacheWriteKnown bool
	Cost            *float64
	UsageKnown      bool
}

type Request struct {
	ReasoningLevel  string
	Config          domain.Provider
	Model           domain.LanguageModel
	MaxOutputTokens int
	StopSequences   []string

	System   string
	Messages []domain.Message
	Tools    []Tool // Populated by scripted Codex fixtures.
	CacheKey string
	// OnText is used by scripted Codex fixtures. Auxiliary requests consume completed answers.
	OnText func(string)
}

type Client interface {
	Complete(context.Context, Request) (Result, error)
}

// Providers can expose more than one inference protocol. The selected adapter
// carries the protocol through the HTTP request, stream decoder and accounting.
type inferenceProtocol string

const (
	protocolResponses       inferenceProtocol = "/responses"
	protocolChatCompletions inferenceProtocol = "/chat/completions"
	protocolMessages        inferenceProtocol = "/messages"
	protocolGenerateContent inferenceProtocol = ":generateContent"
)

type HTTPClient struct {
	HTTP        *http.Client
	idleTimeout time.Duration
}

func New() *HTTPClient {
	return &HTTPClient{
		HTTP: &http.Client{},
	}
}

var personalProviderHTTP = func() *http.Client {
	client := netguard.HTTPClient(false)
	// Inference streams have their own activity and request deadlines.
	client.Timeout = 0
	client.Transport.(*http.Transport).ResponseHeaderTimeout = 0
	return client
}()

func (client *HTTPClient) httpForProvider(provider domain.Provider) *http.Client {
	if provider.OwnerID != "" {
		return personalProviderHTTP
	}
	return client.HTTP
}

func Validate(configuration *domain.Provider) error {
	if err := applyDefaults(configuration); err != nil {
		return err
	}
	if hosted.Kind(configuration.Kind) {
		return hosted.ValidateProvider(configuration)
	}

	u, err := url.Parse(configuration.BaseURL)
	if err != nil ||
		u.Host == "" ||
		u.User != nil ||
		u.RawQuery != "" ||
		u.Fragment != "" ||
		(u.Scheme != "https" &&
			u.Scheme != "http") {
		return errors.New("invalid provider URL")
	}

	// Do not accidentally configure a plain OpenAI-compatible connection to a
	// service that needs application-layer encryption.
	if !EncryptedProvider(configuration.Kind) && confidentialHost(u.Hostname()) {
		return errors.New("select the matching encrypted provider for this endpoint")
	}

	if u.Scheme == "http" &&
		u.Hostname() != "localhost" &&
		u.Hostname() != "127.0.0.1" &&
		u.Hostname() != "::1" {
		return errors.New("remote provider URL requires HTTPS")
	}
	if configuration.OwnerID != "" && u.Scheme != "https" {
		return errors.New("personal provider URL requires HTTPS")
	}

	return nil
}

func (client *HTTPClient) post(
	ctx context.Context,
	configuration domain.Provider,
	endpoint string,
	body any,
	protocol inferenceProtocol,
) (map[string]any, error) {
	encoded, err := json.Marshal(body)
	if err != nil {
		return nil, err
	}
	encoded, err = (RequestPolicy{Provider: configuration.Kind}).Prepare(encoded)
	if err != nil {
		return nil, err
	}

	if err := ctx.Err(); err != nil {
		return nil, err
	}
	started := time.Now()
	requestContext, activity := watchProviderActivity(ctx, client.idleTimeout)
	defer activity.close()
	if EncryptedProvider(configuration.Kind) {
		if endpoint != "/chat/completions" || protocol != protocolChatCompletions {
			return nil, errors.New("unsupported encrypted inference protocol")
		}
		result, status, failure := encryptedChat(requestContext, configuration, encoded)
		if ctx.Err() != nil {
			failure = ctx.Err()
		} else if errors.Is(context.Cause(requestContext), errProviderIdle) {
			failure = errProviderIdle
		}
		observeAttempt(ctx, protocol, started, len(encoded), status, result, failure)
		return result, failure
	}
	req, err := http.NewRequestWithContext(
		requestContext,
		"POST",
		strings.TrimRight(configuration.BaseURL, "/")+endpoint,
		bytes.NewReader(encoded),
	)
	if err != nil {
		return nil, err
	}

	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Accept", "application/json")
	ApplyPrivacyHeaders(configuration.Kind, req.Header)
	object, _ := body.(map[string]any)
	if object["stream"] == true || strings.HasSuffix(endpoint, "?alt=sse") {
		req.Header.Set("Accept", "text/event-stream")
	}

	credential := configuration.Credential

	if configuration.OAuth != nil {
		credential = configuration.OAuth.AccessToken
	}

	if configuration.Kind == "anthropic" {
		req.Header.Set("x-api-key", credential)
	} else if configuration.Kind == "gemini" {
		if configuration.AuthMode == "oauth" && configuration.OAuth != nil {
			req.Header.Set("Authorization", "Bearer "+credential)
			req.Header.Set("x-goog-user-project", configuration.OAuthProjectID)
		} else {
			req.Header.Set("x-goog-api-key", credential)
		}
	} else if configuration.Kind != "openai" && credential != "" {
		req.Header.Set("Authorization", "Bearer "+credential)
	}
	if protocol == protocolMessages {
		req.Header.Set("anthropic-version", "2023-06-01")
	}

	if configuration.Kind == "featherless" {
		req.Header.Set("HTTP-Referer", "https://github.com/lklehnert/zentrale")
		req.Header.Set("X-Title", "Zentrale")
	}

	if configuration.Kind == "openai" {
		setOpenAIHeaders(req.Header, configuration, asString(object["prompt_cache_key"]))
	}

	defer req.Body.Close()

	// Each call is either a connectivity check or explicitly authorized
	// inference. A failed or redirected POST may already have incurred costs.
	direct := *client.httpForProvider(configuration)
	direct.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	response, failure := direct.Do(req)
	var result map[string]any
	var status int
	if failure == nil {
		defer response.Body.Close()
		status = response.StatusCode
		activity.touch()
		response.Body = &activeProviderBody{ReadCloser: response.Body, activity: activity}
		result, failure = decodeProviderResponse(response, protocol)
		if failure == nil && (result["error"] != nil || result["status"] == "failed" || result["status"] == "incomplete") {
			failure = responseFailure(result)
		}
	} else {
		failure = fmt.Errorf("provider request failed: %w", failure)
	}
	if ctx.Err() != nil {
		failure = ctx.Err()
	} else if errors.Is(context.Cause(requestContext), errProviderIdle) && status < 300 && !IsCyberPolicyError(failure) {
		failure = errProviderIdle
	}
	observeAttempt(ctx, protocol, started, int(req.ContentLength), status, result, failure)
	if failure != nil {
		return nil, failure
	}

	return result, nil
}

func setOpenAIHeaders(header http.Header, configuration domain.Provider, key string) {
	credential := configuration.Credential
	if configuration.OAuth != nil {
		credential = configuration.OAuth.AccessToken
		header.Set("originator", "zentrale")
		if configuration.OAuth.AccountID != "" {
			header.Set("ChatGPT-Account-Id", configuration.OAuth.AccountID)
		}
		if configuration.AuthMode == "device" && key != "" && len(key) <= 256 && strings.IndexFunc(key, func(c rune) bool { return c < 32 || c > 126 }) == -1 {
			header.Set("session-id", key)
			header.Set("thread-id", key)
		}
	}
	if credential != "" {
		header.Set("Authorization", "Bearer "+credential)
	}
}

func sanitizeResponseFailure(failure error, configuration domain.Provider) error {
	var responseError *ResponseError
	if errors.As(failure, &responseError) {
		secrets := []string{configuration.Credential}

		if configuration.OAuth != nil {
			secrets = append(secrets, configuration.OAuth.AccessToken, configuration.OAuth.RefreshToken)
		}

		redact := func(value string) string {
			for _, secret := range secrets {
				if secret != "" {
					value = strings.ReplaceAll(value, secret, "[redacted]")
				}
			}

			return value
		}

		// Redact before shortening diagnostics, including secrets crossing the
		// display limit. Truncating first could expose a credential prefix.
		responseError.Code = diagnosticField(redact(responseError.Code), 128)
		responseError.Message = diagnosticField(redact(responseError.Message), 2000)
		responseError.Param = diagnosticField(redact(responseError.Param), 256)
		responseError.Reason = diagnosticField(redact(responseError.Reason), 128)
	}

	return failure
}

func (client *HTTPClient) Complete(ctx context.Context, request Request) (result Result, err error) {
	defer func() {
		if IsOutputLimitError(err) {
			result = failedResponseUsage(err)
		}
		err = sanitizeResponseFailure(err, request.Config)
	}()

	if request.Model.ID == "" || strings.ContainsAny(request.Model.ID, "?#\r\n") {
		return Result{}, errors.New("select an available language model")
	}

	if err := Validate(&request.Config); err != nil {
		return Result{}, err
	}
	if hosted.Kind(request.Config.Kind) {
		return Result{}, errors.New("use the hosted inference tool for this provider")
	}
	if request.Config.Kind == "featherless" && strings.TrimSpace(request.Config.Credential) == "" {
		return Result{}, errors.New("connect Featherless with an API key before requesting inference")
	}

	protocol := protocolChatCompletions
	switch request.Config.Kind {
	case "openai":
		protocol = protocolResponses
	case "anthropic":
		protocol = protocolMessages
	case "gemini":
		protocol = protocolGenerateContent
	case "commandcode":
		if strings.TrimSpace(request.Config.Credential) == "" {
			return Result{}, errors.New("connect Command Code MOAT with an API key before requesting inference")
		}
		protocol = inferenceProtocol(request.Model.InferenceEndpoint)
		if protocol != protocolMessages && protocol != protocolChatCompletions {
			return Result{}, errors.New("selected model has no supported Command Code endpoint; refresh available models")
		}
	}
	body, err := protocol.body(request)
	if err != nil {
		return Result{}, err
	}
	var data map[string]any
	if protocol == protocolChatCompletions {
		data, err = client.ChatCompletion(ctx, request.Config, body)
	} else {
		endpoint := string(protocol)
		if protocol == protocolGenerateContent {
			endpoint = "/models/" + url.PathEscape(request.Model.ID) + endpoint
		}
		data, err = client.post(ctx, request.Config, endpoint, body, protocol)
	}
	if err != nil {
		return Result{}, err
	}
	return protocol.reply(data)
}

func asObject(item any) map[string]any {
	message, _ := item.(map[string]any)
	if message == nil {
		return map[string]any{}
	}

	return message
}

func asArray(item any) []any {
	s, _ := item.([]any)

	return s
}

func asString(item any) string {
	s, _ := item.(string)

	return s
}
