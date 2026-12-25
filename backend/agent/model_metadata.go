package agent

import (
	"errors"
	"math"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

// Some account catalogs omit context limits or prices. Explicit estimates belong
// to a discovered model, never to provider configuration or model availability.
func (engine *Engine) SaveModelMetadata(providerID, modelID string, metadata domain.ModelMetadata) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()

	if metadata.ContextWindow < 1024 || metadata.ContextWindow > 10000000 {
		return errors.New("context window must contain 1024–10000000 tokens")
	}

	for _, price := range []float64{metadata.InputPrice, metadata.OutputPrice, metadata.CachedPrice} {
		if math.IsNaN(price) || math.IsInf(price, 0) || price < 0 {
			return errors.New("token prices must be finite and non-negative")
		}
	}

	s, err := engine.Store.ModelSelection("", domain.ModelChoice{ProviderID: providerID, ModelID: modelID})
	if err != nil {
		return err
	}

	if err := s.Check(s.Owner); err != nil {
		return err
	}
	model := s.Model
	applyModelMetadata(&model, metadata)
	id := modelResourceID(providerID, modelID)
	if err := engine.Store.SaveResources([]datastore.ResourceWrite{
		{Kind: "model_metadata", ID: id, Parent: providerID, Value: metadata},
		{Kind: "model", ID: id, Parent: providerID, Value: model},
	}); err != nil {
		return err
	}

	engine.Emit("model", "", model)

	return nil
}

func applyModelMetadata(model *domain.LanguageModel, metadata domain.ModelMetadata) {
	model.ContextWindow = metadata.ContextWindow
	model.InputPrice = metadata.InputPrice
	model.OutputPrice = metadata.OutputPrice
	model.CachedPrice = metadata.CachedPrice
	model.PricesKnown = metadata.PricesKnown
	model.MetadataEstimated = true
}
