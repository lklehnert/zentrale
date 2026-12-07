package agent

import (
	"context"
	"errors"
	"testing"
	"time"
)

func TestSharedReviewGateSerializesAndCancelsQueuedReviews(t *testing.T) {
	engine := &Engine{}
	release, err := engine.acquireReview(context.Background(), "shared")
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Millisecond)
	defer cancel()
	if releaseOther, err := engine.acquireReview(ctx, "shared"); !errors.Is(err, context.DeadlineExceeded) {
		if releaseOther != nil {
			releaseOther()
		}
		t.Fatal("parallel review entered shared context", err)
	}
	independent, err := engine.acquireReview(context.Background(), "other-family")
	if err != nil {
		t.Fatal(err)
	}
	independent()
	release()
	after, err := engine.acquireReview(context.Background(), "shared")
	if err != nil {
		t.Fatal("cancellation leaked review gate", err)
	}
	after()
}
