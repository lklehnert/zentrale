package agent

import (
	"context"
	"errors"
	"fmt"
	"time"

	"github.com/lklehnert/zentrale/remote"
)

// An interactive connection check gets one fresh time budget. Background
// conversations use the worker schedule and never enter this loop.
func retryConnectionPreparation(ctx context.Context, budget, backoff time.Duration, prepare func(context.Context) error) error {
	const attempts = 2
	for attempt := 1; attempt <= attempts; attempt++ {
		if err := ctx.Err(); err != nil {
			return err
		}

		bounded, cancel := context.WithTimeout(ctx, budget)
		err := prepare(bounded)
		if err == nil {
			err = bounded.Err()
		}
		cancel()
		if err == nil {
			return ctx.Err()
		}
		if parentError := ctx.Err(); parentError != nil {
			return parentError
		}
		if requiresIntervention(err) {
			return err
		}
		if attempt == attempts {
			return fmt.Errorf("project preparation failed after %d attempts: %w", attempts, err)
		}

		timer := time.NewTimer(backoff)
		select {
		case <-ctx.Done():
			timer.Stop()
			return ctx.Err()
		case <-timer.C:
		}
	}
	panic("unreachable")
}

func waitingForPool(err error) bool {
	var failure *remote.PoolUnavailableError
	return errors.As(err, &failure) && (failure.Occupied > 0 || failure.Reserved > 0)
}
