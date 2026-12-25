package domain

import "slices"

type ModelPresetPolicy struct {
	Revision   int           `json:"revision"`
	Configured bool          `json:"configured"`
	Presets    []ModelChoice `json:"presets"`
	Defaults   ModelDefaults `json:"defaults"`
}

// Catalog lookups keep the two defaults after the ordered releases.
func (p ModelPresetPolicy) Choices() []ModelChoice {
	return append(slices.Clone(p.Presets), p.Defaults.Main, p.Defaults.Approver)
}
