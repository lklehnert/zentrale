package agent

/*
#cgo LDFLAGS: ${SRCDIR}/libzentrale_engine.a
#include "libzentrale_engine.h"
#include <stdbool.h>
#include <stdint.h>
typedef enum { Idle, Pending, Queued } Delivery;
typedef struct { bool pending, queued, awaiting_dispatch, dispatched; } Inbox;
typedef struct { Delivery delivery; bool resume, continuation; uint32_t delay_seconds; } Plan;
Plan zentrale_schedule(Inbox inbox, bool unfinished, bool stopped, uint32_t attempt);
*/
import "C"

import (
	"time"

	"github.com/lklehnert/zentrale/domain"
)

type inputPlan struct {
	delivery, dispatched []domain.AgentInput
	resume, continuation bool
	delay                time.Duration
}

// Preserve database order. Only receipt state crosses the language boundary.
func planInputs(inputs []domain.AgentInput, unfinished, stopped bool, attempt int) inputPlan {
	var plan inputPlan
	var pending, queued []domain.AgentInput
	var inbox C.Inbox
	for i, input := range inputs {
		switch input.Status {
		case "pending":
			pending = append(pending, input)
		case "active":
			if input.AwaitingCodex {
				inbox.awaiting_dispatch = true
			} else {
				plan.dispatched = append(plan.dispatched, input)
			}
		case "queued":
			if queued == nil {
				queued = inputs[i : i+1]
			}
		}
	}
	inbox.pending = C.bool(len(pending) > 0)
	inbox.queued = C.bool(queued != nil)
	inbox.dispatched = C.bool(len(plan.dispatched) > 0)
	result := C.zentrale_schedule(inbox, C.bool(unfinished), C.bool(stopped), C.uint32_t(attempt))
	switch result.delivery {
	case C.Pending:
		plan.delivery = pending
	case C.Queued:
		plan.delivery = queued
	}
	plan.resume, plan.continuation = bool(result.resume), bool(result.continuation)
	plan.delay = time.Duration(result.delay_seconds) * time.Second
	return plan
}
