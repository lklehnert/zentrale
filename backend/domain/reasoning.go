package domain

/*
#cgo LDFLAGS: ${SRCDIR}/../agent/libzentrale_engine.a
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
typedef struct { const char *ptr; size_t len; } EffortText;
EffortText zentrale_inferred(_GoString_,_GoString_);
EffortText zentrale_effort(_GoString_,_GoString_,_GoString_,_GoString_,bool);
EffortText zentrale_select_effort(_GoString_,_GoString_,_GoString_,_GoString_,_GoString_,bool,bool,EffortText*);
bool zentrale_level(_GoString_);
*/
import "C"

import (
	"errors"
	"strings"
)

func effortText(v C.EffortText) string { return C.GoStringN(v.ptr, C.int(v.len)) }

func ReasoningLevels(kind, model string) []string {
	return strings.Fields(effortText(C.zentrale_inferred(kind, model)))
}

func ReasoningLevel(level string) bool { return bool(C.zentrale_level(level)) }

func ResolveReasoningLevel(kind, model, requested, role string) string {
	return ResolveModelReasoningLevel(kind, LanguageModel{ID: model}, requested, role)
}

func ResolveModelReasoningLevel(kind string, model LanguageModel, requested, role string) string {
	return effortText(C.zentrale_effort(kind, model.ID, strings.Join(model.ReasoningLevels, " "), requested, C.bool(role == "approver")))
}

func SelectReasoning(kind string, model LanguageModel, choice ModelChoice, role string, initial string, released bool) (ModelChoice, error) {
	var msg C.EffortText
	effort := C.zentrale_select_effort(kind, choice.ModelID, strings.Join(model.ReasoningLevels, " "), choice.ReasoningLevel, initial, C.bool(released), C.bool(role == "approver"), &msg)
	if msg.len != 0 {
		return choice, errors.New(effortText(msg))
	}
	choice.ReasoningLevel = effortText(effort)
	return choice, nil
}
