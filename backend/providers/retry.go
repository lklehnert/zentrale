package providers

import (
	"context"
	"errors"
	"fmt"
	"io"
	"math/rand/v2"
	"net"
	"net/http"
	"strconv"
	"strings"
	"syscall"
	"time"
)

const providerAttempts = 4
const maximumRetryWait = 30 * time.Second

type attemptResult struct {
	data          map[string]any
	status, bytes int
	retryAfter    string
	err           error
}

func (client *HTTPClient) postWithRetry(httpClient *http.Client, original *http.Request, stream streamRequest) (map[string]any, error) {
	if stream.singleAttempt {
		direct := *httpClient
		direct.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
		httpClient = &direct
	}
	return client.sendWithRetry(original.Context(), "http", stream, func(ctx context.Context, activity *providerActivity) attemptResult {
		request := original.Clone(ctx)
		var err error
		request.Body, err = original.GetBody()
		if err != nil {
			return attemptResult{err: err}
		}
		response, err := httpClient.Do(request)
		attempt := attemptResult{bytes: int(original.ContentLength)}
		if err != nil {
			attempt.err = fmt.Errorf("provider request failed: %w", err)
			return attempt
		}
		defer response.Body.Close()
		attempt.status = response.StatusCode
		attempt.retryAfter = response.Header.Get("Retry-After")
		activity.touch()
		response.Body = &activeProviderBody{ReadCloser: response.Body, activity: activity}
		attempt.data, attempt.err = decodeProviderResponse(response, stream)
		return attempt
	})
}

func (client *HTTPClient) sendWithRetry(ctx context.Context, transport string, stream streamRequest, send func(context.Context, *providerActivity) attemptResult) (map[string]any, error) {
	attempts := providerAttempts
	if stream.singleAttempt {
		attempts = 1
	}
	var totalWait time.Duration
	for attempt := 0; ; attempt++ {
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		started := time.Now()
		attemptContext, activity := watchProviderActivity(ctx, client.idleTimeout)
		result := send(attemptContext, activity)
		cause := context.Cause(attemptContext)
		activity.close()
		failure := result.err
		if failure == nil && (result.data["error"] != nil || result.data["status"] == "failed" || result.data["status"] == "incomplete") {
			failure = responseFailure(result.data)
		}
		if ctx.Err() != nil {
			failure = ctx.Err()
		} else if errors.Is(cause, errProviderIdle) && result.status < 300 && !IsCyberPolicyError(failure) {
			failure = errProviderIdle
		}
		observeAttempt(ctx, transport, stream.protocol, started, result.bytes, result.status, result.data, failure)
		if failure == nil {
			return result.data, nil
		}
		if attempt+1 == attempts || !temporaryProviderFailure(failure) || ctx.Err() != nil {
			return nil, failure
		}
		delay := time.Duration(float64(time.Second*(1<<attempt)) * (0.9 + rand.Float64()*0.2))
		if advice, valid := providerRetryAfter(result.retryAfter, time.Now()); valid {
			delay = advice
		}
		if totalWait+delay > maximumRetryWait {
			return nil, failure
		}
		totalWait += delay
		wait := client.waitRetry
		if wait == nil {
			wait = waitForProviderRetry
		}
		if err := wait(ctx, delay); err != nil {
			return nil, err
		}
	}
}

func temporaryProviderFailure(failure error) bool {
	if IsCyberPolicyError(failure) || IsOutputLimitError(failure) {
		return false
	}

	var readFailure *providerReadError
	if errors.As(failure, &readFailure) {
		return true
	}

	var httpFailure *HTTPError
	if errors.As(failure, &httpFailure) {
		return temporaryProviderError(httpFailure)
	}

	var responseFailure *ResponseError
	if errors.As(failure, &responseFailure) {
		switch strings.ToLower(responseFailure.Code) {
		case "server_error", "internal_server_error", "server_is_overloaded", "overloaded_error", "rate_limit_error", "rate_limit_exceeded":
			return true
		default:
			// A gateway can report a timeout inside an already open stream.
			status := responseFailure.status
			return (status == http.StatusRequestTimeout || status == http.StatusGatewayTimeout) &&
				!IsContextLimitError(failure) && temporaryProviderError(&HTTPError{Status: status, Code: responseFailure.Code})
		}
	}

	if errors.Is(failure, errProviderIdle) || errors.Is(failure, errStreamInterrupted) ||
		errors.Is(failure, context.DeadlineExceeded) || errors.Is(failure, io.ErrUnexpectedEOF) ||
		errors.Is(failure, io.EOF) || errors.Is(failure, syscall.ECONNRESET) ||
		errors.Is(failure, syscall.ECONNREFUSED) || errors.Is(failure, syscall.EPIPE) {
		return true
	}

	var networkFailure net.Error
	return errors.As(failure, &networkFailure) && networkFailure.Timeout()
}

func temporaryProviderError(failure *HTTPError) bool {
	switch strings.ToLower(failure.Code) {
	case "insufficient_quota", "billing_hard_limit_reached", "billing_not_active", "credit_balance_too_low", "quota_exceeded":
		return false
	}

	switch failure.Status {
	case 408, 429, 500, 502, 503, 504, 529:
		return true
	default:
		return false
	}
}

func providerRetryAfter(value string, now time.Time) (time.Duration, bool) {
	value = strings.TrimSpace(value)
	if seconds, err := strconv.ParseUint(value, 10, 64); err == nil {
		if seconds > uint64(maximumRetryWait/time.Second) {
			return maximumRetryWait + time.Second, true
		}

		return time.Duration(seconds) * time.Second, true
	}

	deadline, err := http.ParseTime(value)
	if err != nil {
		return 0, false
	}

	return max(0, deadline.Sub(now)), true
}

func waitForProviderRetry(ctx context.Context, delay time.Duration) error {
	timer := time.NewTimer(delay)
	defer timer.Stop()

	select {
	case <-ctx.Done():
		return ctx.Err()
	case <-timer.C:
		return nil
	}
}
