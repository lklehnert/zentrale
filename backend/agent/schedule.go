package agent

/*
#cgo LDFLAGS: ${SRCDIR}/libzentrale_engine.a
#include "libzentrale_engine.h"
#include <stdbool.h>
#include <stdint.h>
typedef enum { Idle, Pending, Queued } Delivery;
typedef struct { bool pending, queued, awaiting_dispatch, dispatched; } Inbox;
typedef struct { Delivery delivery; bool resume, continuation; uint32_t delay_seconds; } Plan;
typedef enum { Deliver, Steer, Rejected, Complete, Interrupt, Pause, Block, Resume, Cancel, CancelGoal } InputEvent;
typedef struct { const char *ptr; size_t len; } Text;
typedef struct { Text status; bool delivered, awaiting; } Update;
typedef struct { Text status, error; } Admission;
bool zentrale_valid_id(_GoString_);
size_t zentrale_queue_capacity(void);
Admission zentrale_admit(_GoString_ id, _GoString_ mode, _GoString_ prompt, size_t files);
Text zentrale_answer(_GoString_ status, _GoString_ answer);
Update zentrale_transition(_GoString_ status, bool delivered, bool awaiting, InputEvent event);
Delivery zentrale_observe(Inbox *inbox, _GoString_ status, bool awaiting);
Plan zentrale_schedule(Inbox inbox, bool unfinished, bool stopped, uint32_t attempt);
*/
import "C"

import (
	"errors"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

type inputEvent = C.InputEvent

const (
	deliverInput     = C.Deliver
	steerInput       = C.Steer
	rejectInput      = C.Rejected
	completeInputs   = C.Complete
	interruptInputs  = C.Interrupt
	pauseInputs      = C.Pause
	blockInputs      = C.Block
	resumeInputs     = C.Resume
	cancelInput      = C.Cancel
	cancelGoalInputs = C.CancelGoal
)

var queueCapacity = int(C.zentrale_queue_capacity())

func validInputID(id string) bool { return bool(C.zentrale_valid_id(id)) }

func admitInput(id, mode, text string, files int) (string, error) {
	result := C.zentrale_admit(id, mode, text, C.size_t(files))
	if result.error.len != 0 {
		return "", errors.New(C.GoStringN(result.error.ptr, C.int(result.error.len)))
	}
	return C.GoStringN(result.status.ptr, C.int(result.status.len)), nil
}

func validateAnswer(status, answer string) error {
	if e := C.zentrale_answer(status, answer); e.len != 0 {
		return errors.New(C.GoStringN(e.ptr, C.int(e.len)))
	}
	return nil
}

func transition(input *domain.AgentInput, event inputEvent) bool {
	change := C.zentrale_transition(input.Status, C.bool(!input.DeliveredAt.IsZero()), C.bool(input.AwaitingCodex), event)
	if change.status.len == 0 {
		return false
	}
	input.Status = C.GoStringN(change.status.ptr, C.int(change.status.len))
	input.AwaitingCodex = bool(change.awaiting)
	if !change.delivered {
		input.DeliveredAt = time.Time{}
	} else if input.DeliveredAt.IsZero() {
		input.DeliveredAt = time.Now().UTC()
	}
	return true
}

// Mutate copies, leaving the snapshot available to other parts of the transaction.
func inputChanges(agentID string, inputs []domain.AgentInput, event inputEvent) []datastore.ResourceWrite {
	var writes []datastore.ResourceWrite
	for _, input := range inputs {
		if transition(&input, event) {
			writes = append(writes, agentInputWrite(agentID, input))
		}
	}
	return writes
}

type inputPlan struct {
	delivery             []domain.AgentInput
	resume, continuation bool
	delay                time.Duration
}

func planInputs(inputs []domain.AgentInput, unfinished, stopped bool, attempt int) inputPlan {
	var candidates [3][]domain.AgentInput
	var inbox C.Inbox
	for _, input := range inputs {
		slot := C.zentrale_observe(&inbox, input.Status, C.bool(input.AwaitingCodex))
		if slot != C.Idle {
			candidates[slot] = append(candidates[slot], input)
		}
	}
	result := C.zentrale_schedule(inbox, C.bool(unfinished), C.bool(stopped), C.uint32_t(attempt))
	return inputPlan{
		delivery: candidates[result.delivery],
		resume:   bool(result.resume), continuation: bool(result.continuation),
		delay: time.Duration(result.delay_seconds) * time.Second,
	}
}
