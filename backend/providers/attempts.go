package providers

import (
	"context"
	"errors"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

type attemptObserverKey struct{}

func WithAttemptObserver(ctx context.Context, observer func(domain.InferenceAttempt)) context.Context {
	return context.WithValue(ctx, attemptObserverKey{}, observer)
}

func observeAttempt(ctx context.Context, protocol inferenceProtocol, started time.Time, sent, status int, result map[string]any, failure error) {
	observer, _ := ctx.Value(attemptObserverKey{}).(func(domain.InferenceAttempt))
	if observer == nil {
		return
	}
	usage := Result{}
	readUsage(&usage, result, protocol)
	if !usage.UsageKnown && IsOutputLimitError(failure) {
		usage = failedResponseUsage(failure)
	}
	observer(domain.InferenceAttempt{
		Transport: "http", DurationMillis: int(time.Since(started).Milliseconds()), SentBytes: sent,
		Status: status, Outcome: attemptOutcome(failure), InputTokens: usage.InputTokens,
		OutputTokens: usage.OutputTokens, CachedTokens: usage.CachedTokens,
		TokensKnown: usage.UsageKnown, CacheReadKnown: usage.CacheReadKnown,
	})
}

// Categories are deliberately fixed strings; server diagnostics can contain
// secrets and are not copied into persistent traces.
func attemptOutcome(failure error) string {
	switch {
	case failure == nil:
		return "completed"
	case errors.Is(failure, context.Canceled):
		return "canceled"
	case errors.Is(failure, context.DeadlineExceeded):
		return "deadline"
	case errors.Is(failure, errProviderIdle):
		return "idle_timeout"
	case errors.Is(failure, errStreamInterrupted):
		return "stream_interrupted"
	case IsOutputLimitError(failure):
		return "output_limit"
	}
	var httpFailure *HTTPError
	if errors.As(failure, &httpFailure) {
		return "http_error"
	}
	var responseFailure *ResponseError
	if errors.As(failure, &responseFailure) {
		return "response_error"
	}
	return "transport_error"
}
