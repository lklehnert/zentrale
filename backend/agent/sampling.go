package agent

import (
	"context"
	"errors"
)

var errSamplingSteered = errors.New("model sampling superseded by steering")

type agentSampling struct {
	cancel        context.CancelCauseFunc
	interruptible bool // Protected by engine.mu.
	agentID       string
	revision      uint64
}

type agentSamplingKey struct{}

// Only the read-only model request can be preempted by steering. Tools, their
// receipts and provider settlement use their existing completion boundaries.
func (engine *Engine) beginSampling(ctx context.Context, agentID string, revision uint64) (context.Context, func(), bool) {
	engine.mu.Lock()
	defer engine.mu.Unlock()
	if ctx.Err() != nil || revision != engine.inputRevisions[agentID] {
		return ctx, nil, false
	}
	ctx, cancel := context.WithCancelCause(ctx)
	sampling := &agentSampling{cancel: cancel, interruptible: true, agentID: agentID, revision: revision}
	if engine.activeSampling == nil {
		engine.activeSampling = make(map[string]*agentSampling)
	}
	engine.activeSampling[agentID] = sampling
	return context.WithValue(ctx, agentSamplingKey{}, sampling), func() {
		engine.mu.Lock()
		if engine.activeSampling[agentID] == sampling {
			delete(engine.activeSampling, agentID)
		}
		engine.mu.Unlock()
		cancel(nil)
	}, true
}

func (engine *Engine) samplingSuperseded(ctx context.Context) bool {
	sampling, ok := ctx.Value(agentSamplingKey{}).(*agentSampling)
	if !ok {
		return false
	}
	engine.mu.Lock()
	defer engine.mu.Unlock()
	return engine.inputRevisions[sampling.agentID] != sampling.revision
}

func (engine *Engine) admitSamplingRequest(ctx context.Context, singleAttempt bool) error {
	if sampling, ok := ctx.Value(agentSamplingKey{}).(*agentSampling); ok {
		engine.mu.Lock()
		// Finishing the current request lets quota-bound accounts settle usage
		// when the provider only reports its bill at the end of the stream.
		sampling.interruptible = !singleAttempt
		engine.mu.Unlock()
	}
	return ctx.Err()
}
