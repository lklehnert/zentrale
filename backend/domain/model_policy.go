package domain

/*
#cgo LDFLAGS: ${SRCDIR}/../agent/libzentrale_engine.a
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
char *zentrale_model_policy(_GoString_ old, _GoString_ change, bool enabled, bool selected);
void zentrale_free(char *);
*/
import "C"

import (
	"encoding/json"
	"errors"
)

type ModelPresetPolicy struct {
	Revision   int           `json:"revision"`
	Configured bool          `json:"configured"`
	Presets    []ModelChoice `json:"presets"`
	Defaults   ModelDefaults `json:"defaults"`
}

// ReleasePolicy normalizes historical releases and applies optional administrator edits.
func ReleasePolicy(raw, change string, enabled, selected bool) (ModelPresetPolicy, error) {
	var out ModelPresetPolicy
	result := C.zentrale_model_policy(raw, change, C.bool(enabled), C.bool(selected))
	if result == nil {
		return out, errors.New("invalid model policy")
	}
	defer C.zentrale_free(result)
	err := json.Unmarshal([]byte(C.GoString(result)), &out)
	return out, err
}
