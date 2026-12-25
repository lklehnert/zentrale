package netguard

/*
#cgo LDFLAGS: ${SRCDIR}/../agent/libzentrale_engine.a
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
typedef struct ProviderStream ProviderStream;
ProviderStream *zentrale_stream_new(void);
void zentrale_stream_free(ProviderStream *);
char *zentrale_stream_line(ProviderStream *,_GoString_,_GoString_,bool);
bool zentrale_hosted_kind(_GoString_);
bool zentrale_hosted_slug(_GoString_);
char *zentrale_destination(_GoString_,_GoString_,_GoString_);
char *zentrale_result(_GoString_,_GoString_,bool);
void zentrale_free(char *);
*/
import "C"

import (
	"bufio"
	"encoding/json"
	"errors"
	"io"
)

func Hosted(kind string) bool        { return bool(C.zentrale_hosted_kind(kind)) }
func HostedSlug(segment string) bool { return bool(C.zentrale_hosted_slug(segment)) }

type Destination struct {
	URL, Environment, App, Function string
	Path, Verify, Version           string
	Error                           string
}

func Resolve(operation, first, second string) (d Destination, err error) {
	raw := C.zentrale_destination(operation, first, second)
	defer C.zentrale_free(raw)
	if err = json.Unmarshal([]byte(C.GoString(raw)), &d); err == nil && d.Error != "" {
		err = errors.New(d.Error)
	}
	return
}

func FilterResult(payload json.RawMessage, credential string, modal bool) (json.RawMessage, error) {
	result := C.zentrale_result(string(payload), credential, C.bool(modal))
	if result == nil {
		return nil, errors.New("inference provider returned no valid result")
	}
	defer C.zentrale_free(result)
	return json.RawMessage(C.GoString(result)), nil
}

type Reply[T any] struct {
	Result        T
	Failure       map[string]any
	Interrupted   bool
	Error, Reason string
}

var ErrStreamInterrupted = errors.New("provider stream ended before completion")

// Every stream has one scanner and one native decoder. A terminal event
// releases both immediately, even when the upstream keeps the socket open.
func ReadStream[T any](body io.Reader, protocol string, maxLine int, maxTotal int64) (reply Reply[T], err error) {
	stream := C.zentrale_stream_new()
	defer C.zentrale_stream_free(stream)
	input := &io.LimitedReader{R: body, N: maxTotal + 1}
	scanner := bufio.NewScanner(input)
	scanner.Buffer(make([]byte, 4096), maxLine)
	for {
		line := ""
		eof := !scanner.Scan()
		if err := scanner.Err(); err != nil {
			return reply, err
		}
		if input.N == 0 {
			return reply, errors.New("provider response too large")
		}
		if !eof {
			line = scanner.Text()
		}
		raw := C.zentrale_stream_line(stream, protocol, line, C.bool(eof))
		if raw == nil {
			if eof {
				return reply, ErrStreamInterrupted
			}
			continue
		}
		defer C.zentrale_free(raw)
		if err := json.Unmarshal([]byte(C.GoString(raw)), &reply); err != nil {
			return reply, err
		}
		if reply.Interrupted {
			return reply, ErrStreamInterrupted
		}
		if reply.Error != "" {
			return reply, errors.New(reply.Error)
		}
		return reply, nil
	}
}
