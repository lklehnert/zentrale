package agent

import (
	"context"

	"github.com/lklehnert/zentrale/providers"
)

type compactingProvider struct {
	providerFunction
	compact func(context.Context, providers.Request) (providers.Result, error)
}

func (provider compactingProvider) Compact(ctx context.Context, request providers.Request) (providers.Result, error) {
	return provider.compact(ctx, request)
}
