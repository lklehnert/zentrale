package providers

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"mime"
	"net/http"
	"strings"
)

const maximumJSONResponseBytes = 16 * 1024 * 1024

type HTTPError struct {
	Status int
	Code   string
	Param  string

	contextLimit bool
}

func (failure *HTTPError) Error() string {
	if IsCyberPolicyError(failure) {
		return (&ResponseError{Code: "cyber_policy"}).Error()
	}
	if failure.Status == http.StatusBadRequest {
		if IsContextLimitError(failure) {
			return "provider HTTP 400 (context length exceeded)"
		}
		return "provider HTTP 400 (bad request)"
	}
	return fmt.Sprintf("provider HTTP %d (check model, credentials and endpoint)", failure.Status)
}

func providerHTTPFailure(response *http.Response) *HTTPError {
	failure := &HTTPError{Status: response.StatusCode}
	if response.Body == nil {
		return failure
	}

	var envelope struct {
		Error struct {
			Code     json.RawMessage `json:"code"`
			Type     string          `json:"type"`
			Param    string          `json:"param"`
			Message  string          `json:"message"`
			Metadata struct {
				ErrorType string `json:"error_type"`
			} `json:"metadata"`
		} `json:"error"`
	}
	_ = json.NewDecoder(io.LimitReader(response.Body, 8192)).Decode(&envelope)

	// Some gateways use a numeric error code. The HTTP status already carries
	// that number, so keep the textual type if there is no textual code.
	_ = json.Unmarshal(envelope.Error.Code, &failure.Code)
	failure.Param = envelope.Error.Param
	if failure.Code == "" {
		failure.Code = envelope.Error.Type
	}
	if failure.Status == http.StatusBadRequest {
		// OpenRouter reports a typed error for upstream failures. Some other
		// responses only describe the limit in prose. Keep the classification
		// for display without retaining the provider text.
		errorType := envelope.Error.Metadata.ErrorType
		failure.contextLimit = strings.EqualFold(errorType, "context_length_exceeded")
		if errorType == "" {
			message := strings.ToLower(envelope.Error.Message)
			failure.contextLimit = strings.Contains(message, "maximum context length") ||
				strings.Contains(message, "context length exceeded") ||
				strings.HasPrefix(message, "prompt is too long") ||
				(strings.Contains(message, "input token count") && strings.Contains(message, "exceeds the maximum number of tokens allowed"))
		}
	}
	return failure
}

func decodeProviderResponse(response *http.Response, stream streamRequest) (map[string]any, error) {
	if response.StatusCode < 200 || response.StatusCode >= 300 {
		return nil, providerHTTPFailure(response)
	}

	body := bufio.NewReader(response.Body)
	mediaType, _, _ := mime.ParseMediaType(response.Header.Get("Content-Type"))
	// Some account endpoints and gateways return SSE with a missing or incorrect
	// Content-Type. Recognize the framing before attempting to decode plain JSON.
	if strings.EqualFold(mediaType, "text/event-stream") || hasEventStreamPrefix(body) {
		return readProviderStream(body, stream)
	}

	data, err := io.ReadAll(io.LimitReader(body, maximumJSONResponseBytes+1))
	if err != nil {
		return nil, err
	}

	if len(data) > maximumJSONResponseBytes {
		return nil, errors.New("provider response too large")
	}

	var result map[string]any
	if err := json.Unmarshal(data, &result); err != nil {
		if truncatedProviderJSON(data) {
			return nil, errStreamInterrupted
		}

		return nil, fmt.Errorf("invalid provider JSON: %w", err)
	}

	return result, nil
}

func truncatedProviderJSON(data []byte) bool {
	var value any
	err := json.NewDecoder(bytes.NewReader(data)).Decode(&value)
	return errors.Is(err, io.ErrUnexpectedEOF) || errors.Is(err, io.EOF)
}

func hasEventStreamPrefix(body *bufio.Reader) bool {
	if prefix, _ := body.Peek(3); string(prefix) == "\xef\xbb\xbf" {
		_, _ = body.Discard(3)
	}

	for range 1024 {
		prefix, _ := body.Peek(1)
		if len(prefix) == 0 || !strings.ContainsRune(" \t\r\n", rune(prefix[0])) {
			break
		}

		_, _ = body.Discard(1)
	}

	prefix, _ := body.Peek(6)
	text := string(prefix)

	return strings.HasPrefix(text, "event:") ||
		strings.HasPrefix(text, "data:") ||
		strings.HasPrefix(text, ":")
}
