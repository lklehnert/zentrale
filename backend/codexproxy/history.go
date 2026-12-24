//go:build cgo

package codexproxy

/*
#include "../agent/libzentrale_engine.h"
#include <stddef.h>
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
