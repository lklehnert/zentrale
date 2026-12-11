package agent

import (
	"context"
	"encoding/json"
	"errors"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/hosted"
)

type hostedInference interface {
	Run(context.Context, domain.Provider, string, map[string]any, time.Duration) (json.RawMessage, error)
	Close()
}

func (engine *Engine) hostedProvider(providerID string) (domain.Provider, error) {
	var provider domain.Provider
	if err := engine.loadProvider(providerID, &provider); err != nil {
		return provider, err
	}
	if !hosted.Kind(provider.Kind) || provider.Credential == "" || (provider.ModalModelID != "" && !provider.Connected) {
		return provider, errors.New("choose a connected Modal, Replicate or fal.ai provider")
	}
	return provider, hosted.ValidateProvider(&provider)
}

func (engine *Engine) callHostedModel(ctx context.Context, reviewed domain.Provider, target string, input map[string]any, timeout time.Duration) (json.RawMessage, error) {
	current, err := engine.hostedProvider(reviewed.ID)
	if err != nil {
		return nil, err
	}
	if current.Kind != reviewed.Kind || current.BaseURL != reviewed.BaseURL || current.Credential != reviewed.Credential ||
		current.BillingMode != reviewed.BillingMode || current.AuthMode != reviewed.AuthMode {
		return nil, errors.New("inference provider changed during review; request approval again")
	}
	return engine.hosted.Run(ctx, current, target, input, timeout)
}
