package agent

import (
	"crypto/sha256"
	"encoding/hex"
)

func nativeContextOwner(configuration inferenceConfig) string {
	provider := configuration.Provider
	account := provider.Credential

	if provider.OAuth != nil {
		account = provider.OAuth.AccountID
	}

	identity := []string{
		provider.ID,
		provider.Kind,
		provider.BaseURL,
		provider.AuthMode,
		account,
		configuration.Model.ID,
	}
	if configuration.Model.InferenceEndpoint != "" {
		identity = append(identity, configuration.Model.InferenceEndpoint)
	}
	digest := sha256.Sum256([]byte(JSON(identity)))

	return hex.EncodeToString(digest[:])
}
