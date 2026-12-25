package agent

import (
	"database/sql"
	"errors"
	"slices"
	"strings"
)

type ModelPolicy struct {
	Restricted bool     `json:"restricted"`
	Models     []string `json:"models"`
}

func (engine *Engine) ModelPolicy(providerID string) (ModelPolicy, error) {
	policy := ModelPolicy{Models: []string{}}
	err := engine.Store.Load("model_policy", providerID, &policy)
	if errors.Is(err, sql.ErrNoRows) {
		err = nil
	}
	return policy, err
}

func (engine *Engine) SaveModelPolicy(providerID string, policy ModelPolicy) (ModelPolicy, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	if len(policy.Models) > 1000 {
		return policy, errors.New("select at most 1000 models")
	}

	models := make([]string, 0, len(policy.Models))
	if policy.Restricted {
		for _, id := range policy.Models {
			id = strings.TrimSpace(id)
			if id == "" {
				continue
			}
			models = append(models, id)
		}
	}
	slices.Sort(models)
	policy.Models = slices.Compact(models)
	if err := engine.Store.CheckModels(providerID, policy.Models); err != nil {
		return policy, err
	}
	if err := engine.Store.Save("model_policy", providerID, providerID, policy); err != nil {
		return policy, err
	}
	engine.Emit("resources", "", nil)
	return policy, nil
}
