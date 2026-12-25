package providers

/*
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
char *zentrale_outbound(_GoString_,_GoString_,_GoString_,_GoString_,bool,bool,bool);
void zentrale_free(char *);
*/
import "C"

import (
	"errors"
	"net/http"
	"unsafe"
)

type RequestPolicy struct {
	Provider, ReviewModel, ReviewEffort string
	Search, Web, NoTools                bool
}

// No decoding or rewriting for pass-through providers.
func (p RequestPolicy) Required() bool {
	return p.NoTools || p.Search || p.ReviewEffort != "" || p.Provider == "openrouter" || p.Provider == "litellm"
}

func (p RequestPolicy) Prepare(raw []byte) ([]byte, error) {
	if !p.Required() {
		return raw, nil
	}
	// Rust only borrows the input for this synchronous call.
	body := C.zentrale_outbound(unsafe.String(unsafe.SliceData(raw), len(raw)), p.Provider, p.ReviewModel, p.ReviewEffort, C.bool(p.Search), C.bool(p.Web), C.bool(p.NoTools))
	if body == nil {
		return nil, errors.New("invalid provider request")
	}
	defer C.zentrale_free(body)
	return []byte(C.GoString(body)), nil
}

func ApplyPrivacyHeaders(kind string, header http.Header) {
	switch kind {
	case "commandcode":
		header.Set("x-cmd-zdr", "1")
	case "litellm":
		header.Set("x-litellm-enable-message-redaction", "true")
	}
}
