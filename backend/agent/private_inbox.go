package agent

/*
#include "libzentrale_engine.h"
#include <stdbool.h>
#include <stdint.h>
bool zentrale_private_input(_GoString_,_GoString_,_GoString_,int64_t,size_t,int64_t);
*/
import "C"

import (
	"context"
	"errors"
	"sync"

	"github.com/lklehnert/zentrale/codexproxy"
)

// One socket producer, one RPC reader. Keep the head until Codex acknowledges
// it. If turn/completed wins the race, it starts the next turn exactly once.
type PrivateInbox struct {
	mu      sync.Mutex
	wake    chan struct{}
	pending []privateInput
	bytes   int
}

type privateInput struct {
	id, token, text string
	file            *PrivateFile
}

func NewPrivateInbox() *PrivateInbox {
	return &PrivateInbox{wake: make(chan struct{}, 1)}
}

func (in *PrivateInbox) Submit(id, text string, file *PrivateFile) bool {
	name, size := "", -1
	if file != nil {
		name, size = file.Name, len(file.Data)
	}
	in.mu.Lock()
	defer in.mu.Unlock()
	if !C.zentrale_private_input(id, text, name, C.int64_t(size), C.size_t(len(in.pending)), C.int64_t(in.bytes)) {
		return false
	}
	if file != nil {
		in.bytes += size
	}
	in.pending = append(in.pending, privateInput{id: id, token: NewID(), text: text, file: file})
	select {
	case in.wake <- struct{}{}:
	default:
	}
	return true
}

func (in *PrivateInbox) next() (privateInput, bool) {
	in.mu.Lock()
	defer in.mu.Unlock()
	if len(in.pending) == 0 {
		return privateInput{}, false
	}
	return in.pending[0], true
}

func (in *PrivateInbox) Pending() bool { _, ok := in.next(); return ok }

func (in *PrivateInbox) remove() {
	in.mu.Lock()
	defer in.mu.Unlock()
	if f := in.pending[0].file; f != nil {
		in.bytes -= len(f.Data)
	}
	in.pending[0] = privateInput{}
	in.pending = in.pending[1:]
	// A buffered submit signal must describe an input still in the queue.
	// In particular, a retry must not wake itself on its own first prompt.
	if len(in.pending) == 0 {
		select {
		case <-in.wake:
		default:
		}
	} else {
		select {
		case in.wake <- struct{}{}:
		default:
		}
	}
}

func (in *PrivateInbox) steering(chat *PrivateChat, emit func(PrivateUpdate), latest *privateInput) *codexproxy.TurnSteering {
	rejected := false
	return &codexproxy.TurnSteering{Wake: in.wake, Deliver: func(ctx context.Context, turnID string) error {
		for !rejected {
			input, ok := in.next()
			if !ok {
				return nil
			}
			if err := ctx.Err(); err != nil {
				return err
			}
			_, text, err := chat.prepare(input)
			if err != nil {
				in.remove()
				emit(PrivateUpdate{Type: "rejected", ID: input.id, More: true})
				continue
			}
			accepted, err := chat.client.Steer(ctx, chat.thread, turnID, input.token, []map[string]any{{"type": "text", "text": text}})
			if err != nil {
				return err
			}
			if !accepted {
				rejected = true
				return nil
			}
			*latest = input
			in.remove()
			emit(PrivateUpdate{Type: "accepted", ID: input.id})
		}
		return nil
	}}
}

func (chat *PrivateChat) Ask(ctx context.Context, in *PrivateInbox, emit func(PrivateUpdate)) (string, error) {
	first, ok := in.next()
	if !ok {
		return "", errors.New("no private question")
	}
	in.remove()
	return chat.run(ctx, first, in, emit)
}
