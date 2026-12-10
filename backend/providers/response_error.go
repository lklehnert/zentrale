package providers

import (
	"errors"
	"strings"
	"unicode"
)

// IsCyberPolicyError reports an explicit provider decision across response formats.
func IsCyberPolicyError(err error) bool {
	var response *ResponseError
	if errors.As(err, &response) {
		return strings.EqualFold(response.Code, "cyber_policy") || strings.EqualFold(response.Reason, "cyber_policy")
	}
	var httpFailure *HTTPError
	return errors.As(err, &httpFailure) && strings.EqualFold(httpFailure.Code, "cyber_policy")
}

// IsContextLimitError accepts a context diagnostic, never a generic HTTP 400.
func IsContextLimitError(err error) bool {
	if IsCyberPolicyError(err) {
		return false
	}
	isLimit := func(value string) bool {
		return strings.EqualFold(value, "context_length_exceeded") || strings.EqualFold(value, "model_context_window_exceeded")
	}
	var response *ResponseError
	if errors.As(err, &response) {
		return isLimit(response.Code) || isLimit(response.Reason)
	}
	var httpFailure *HTTPError
	return errors.As(err, &httpFailure) && (httpFailure.contextLimit || isLimit(httpFailure.Code))
}

// IsOutputLimitError reports an explicitly truncated generation.
func IsOutputLimitError(err error) bool {
	var response *ResponseError
	return errors.As(err, &response) && !IsCyberPolicyError(err) &&
		(outputLimitReason(response.Reason) || outputLimitReason(response.Code))
}

func outputLimitReason(reason string) bool {
	switch strings.ToLower(reason) {
	case "max_output_tokens", "max_tokens", "length":
		return true
	default:
		return false
	}
}

// ResponseError retains the terminal provider diagnostic without retaining the
// response envelope, unfinished text, encrypted reasoning or tool arguments.
type ResponseError struct {
	Code    string
	Message string
	Param   string
	Reason  string
	usage   Result
}

func (failure *ResponseError) Error() string {
	details := []string{}

	if failure.Code != "" {
		details = append(details, diagnosticField(failure.Code, 128))
	}

	if failure.Param != "" {
		details = append(details, "parameter: "+diagnosticField(failure.Param, 256))
	}

	if failure.Reason != "" {
		details = append(details, "reason: "+diagnosticField(failure.Reason, 128))
	}

	text := "provider did not complete the response"

	if len(details) > 0 {
		text += " (" + strings.Join(details, "; ") + ")"
	}

	if failure.Message != "" {
		text += ": " + diagnosticField(failure.Message, 2000)
	}

	if len(details) == 0 && failure.Message == "" {
		text += "; retry the request"
	}

	return text
}

func responseFailure(envelope map[string]any) *ResponseError {
	response := envelope

	if value, ok := envelope["response"].(map[string]any); ok {
		response = value
	}

	detail := response

	if value, ok := response["error"].(map[string]any); ok {
		detail = value
	}

	code := asString(detail["code"])
	if code == "" {
		code = asString(detail["type"])
	}
	failure := &ResponseError{
		Code:    code,
		Message: asString(detail["message"]),
		Param:   asString(detail["param"]),
		Reason:  asString(asObject(response["incomplete_details"])["reason"]),
	}
	if IsOutputLimitError(failure) {
		readUsage(&failure.usage, response, protocolResponses)
	}
	return failure
}

func failedResponseUsage(err error) Result {
	var failure *ResponseError
	if errors.As(err, &failure) {
		return failure.usage
	}
	return Result{}
}

func diagnosticField(value any, limit int) string {
	text := strings.TrimSpace(strings.Map(func(character rune) rune {
		if unicode.IsControl(character) {
			return ' '
		}

		return character
	}, asString(value)))

	characters := []rune(text)
	if len(characters) > limit {
		return string(characters[:limit]) + "…"
	}

	return text
}
