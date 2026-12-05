package agent

import (
	"context"
	"errors"
	"sync/atomic"
)

type toolBatchKey struct{}

var errToolWaitInterrupted = errors.New("not started: a wait returned for new conversation input; reconsider this call after reading it")

func interruptToolBatchAtWait(ctx context.Context) {
	if state, ok := ctx.Value(toolBatchKey{}).(*atomic.Bool); ok {
		state.Store(true)
	}
}

func toolBatchInterrupted(ctx context.Context) bool {
	state, ok := ctx.Value(toolBatchKey{}).(*atomic.Bool)
	return ok && state.Load()
}
