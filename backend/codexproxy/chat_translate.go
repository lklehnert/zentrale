package codexproxy

/*
#cgo LDFLAGS: ${SRCDIR}/../agent/libzentrale_engine.a
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
#include <stdint.h>
typedef struct { uint16_t status; char *body, *tool; } ChatResult;
ChatResult zentrale_chat_request(_GoString_,_GoString_,_GoString_);
ChatResult zentrale_chat_response(_GoString_,_GoString_,_GoString_,_GoString_,bool);
void zentrale_free(char *);
*/
import "C"

import (
	"crypto/rand"
	"encoding/json"
	"errors"
	"unsafe"
)

type wireObject = map[string]any

func wireText(v any) string    { text, _ := v.(string); return text }
func wireMap(v any) wireObject { obj, _ := v.(wireObject); return obj }
func wireArray(v any) []any    { items, _ := v.([]any); return items }

// Only report names from the request's tool list. Provider output (including
// an invented function name) may contain private content.
type toolCallError struct {
	reason, tool string
}

func (e *toolCallError) Error() string { return "invalid provider tool call: " + e.reason }

// The host only needs the declared aliases for preview eligibility and the
// correction budget. Only the Rust translator interprets their definitions.
type chatTools map[string]json.RawMessage
type chatRequest struct {
	Chat   wireObject
	Stream bool
	Tools  chatTools
}

// The slices remain immutable while Rust borrows them synchronously. A
// request can include large inline images, so avoid copying the request body.
func borrow(raw []byte) string { return unsafe.String(unsafe.SliceData(raw), len(raw)) }

func translateRequest(raw []byte, model, reviewer string) (chatRequest, int, error) {
	result := C.zentrale_chat_request(borrow(raw), model, reviewer)
	defer C.zentrale_free(result.body)
	var request chatRequest
	if result.status != 200 {
		return request, int(result.status), errors.New(C.GoString(result.body))
	}
	if json.Unmarshal([]byte(C.GoString(result.body)), &request) != nil {
		return request, 500, errors.New("invalid translated chat request")
	}
	return request, 200, nil
}

func translateResponse(model string, data wireObject, tools chatTools, stream bool) (string, error) {
	reply, err := json.Marshal(data)
	if err != nil {
		return "", errors.New("invalid chat reply")
	}
	registry, err := json.Marshal(tools)
	if err != nil {
		return "", errors.New("invalid tool registry")
	}
	result := C.zentrale_chat_response(model, borrow(reply), borrow(registry), rand.Text(), C.bool(stream))
	defer C.zentrale_free(result.body)
	body := C.GoString(result.body)
	if result.tool != nil {
		defer C.zentrale_free(result.tool)
		return "", &toolCallError{reason: body, tool: C.GoString(result.tool)}
	}
	if result.status != 200 {
		return "", errors.New(body)
	}
	return body, nil
}
