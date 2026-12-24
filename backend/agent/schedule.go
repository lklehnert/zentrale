package agent

/*
#cgo LDFLAGS: ${SRCDIR}/libzentrale_engine.a
#include <stdbool.h>
#include <stdint.h>
typedef enum { Idle, Pending, Queued } Delivery;
typedef struct { bool continuation; uint32_t delay_seconds; } Recovery;
Delivery zentrale_delivery(bool pending, bool active, bool queued);
Recovery zentrale_recovery(uint32_t attempt, bool undelivered, bool interrupted, bool active_goal);
*/
import "C"

import (
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func nextInputs(inputs []domain.AgentInput) []domain.AgentInput {
	var pending, queued []domain.AgentInput
	var active bool
	for i, input := range inputs {
		switch input.Status {
		case "pending":
			pending = append(pending, input)
		case "active":
			active = true
		case "queued":
			if queued == nil {
				queued = inputs[i : i+1]
			}
		}
	}
	switch C.zentrale_delivery(C.bool(len(pending) > 0), C.bool(active), C.bool(queued != nil)) {
	case C.Pending:
		return pending
	case C.Queued:
		return queued
	}
	return nil
}

func recoveryPlan(attempt int, undelivered, interrupted, activeGoal bool) (bool, time.Duration) {
	plan := C.zentrale_recovery(C.uint32_t(attempt), C.bool(undelivered), C.bool(interrupted), C.bool(activeGoal))
	return bool(plan.continuation), time.Duration(plan.delay_seconds) * time.Second
}
