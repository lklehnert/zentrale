//go:build cgo

package codexproxy

/*
#include "../agent/libzentrale_engine.h"
#include <stddef.h>
char *zentrale_side(_GoString_,_GoString_,_GoString_,size_t);
char *zentrale_seed(_GoString_,_GoString_,size_t);
void zentrale_free(char *);
*/
import "C"

import (
	"context"
	"encoding/json"
	"errors"
)

func Seed(ctx context.Context, rpc RPC, threadID string, dialogue json.RawMessage, summary string, byteBudget int) error {
	if byteBudget <= 0 || len(dialogue) == 0 {
		return nil
	}
	body := C.zentrale_seed(borrow(dialogue), summary, C.size_t(byteBudget))
	if body == nil {
		return errors.New("invalid prior dialogue")
	}
	defer C.zentrale_free(body)
	items := json.RawMessage(C.GoString(body))
	if len(items) == 2 {
		return nil
	}
	return rpc.Call(ctx, "thread/inject_items", map[string]any{"threadId": threadID, "items": items}, nil)
}

func OpenSide(ctx context.Context, rpc RPC, parent, cwd string, legacy json.RawMessage, budget int) (string, error) {
	body := C.zentrale_side(parent, cwd, borrow(legacy), C.size_t(max(0, budget)))
	if body == nil {
		return "", errors.New("invalid side conversation history")
	}
	defer C.zentrale_free(body)
	var plan struct {
		Method        string
		Params, Items json.RawMessage
	}
	if err := json.Unmarshal([]byte(C.GoString(body)), &plan); err != nil {
		return "", err
	}
	var reply struct{ Thread struct{ ID string } }
	if err := rpc.Call(ctx, plan.Method, plan.Params, &reply); err != nil {
		return "", err
	}
	id := reply.Thread.ID
	if id == "" {
		return "", errors.New("Codex did not return a side thread")
	}
	return id, rpc.Call(ctx, "thread/inject_items", map[string]any{"threadId": id, "items": plan.Items}, nil)
}

func VMEnvironments(cwd string) []map[string]string {
	if cwd == "" {
		return []map[string]string{}
	}
	return []map[string]string{{"environmentId": "vm", "cwd": cwd}}
}
