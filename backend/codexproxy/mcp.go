package codexproxy

/*
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
#include <stdint.h>
typedef struct { uint16_t status; char *body, *tool; } ToolReply;
ToolReply zentrale_tool_request(_GoString_,_GoString_,_GoString_,_GoString_);
char *zentrale_tool_result(_GoString_,_GoString_,bool);
void zentrale_free(char *);
*/
import "C"

import (
	"context"
	"encoding/json"
	"io"
	"mime"
	"net/http"
	"strings"

	"github.com/lklehnert/zentrale/providers"
)

// Only reachable behind the session's tool capability and request size limit.
// Bind the immutable list to its executor once, before the worker starts.
func ToolEndpoint(server string, tools []providers.Tool, run func(context.Context, string, map[string]any) (any, error)) http.Handler {
	catalog, err := json.Marshal(tools)
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if err != nil {
			w.WriteHeader(500)
			return
		}
		if r.Method != "POST" {
			w.Header().Set("Allow", "POST")
			w.WriteHeader(405)
			return
		}
		if r.Header.Get("Origin") != "" {
			w.WriteHeader(403)
			return
		}
		if t, _, _ := mime.ParseMediaType(r.Header.Get("Content-Type")); t != "application/json" {
			w.WriteHeader(415)
			return
		}
		var acceptsJSON, acceptsStream bool
		for _, raw := range r.Header.Values("Accept") {
			for part := range strings.SplitSeq(raw, ",") {
				t, _, _ := mime.ParseMediaType(strings.TrimSpace(part))
				acceptsJSON = acceptsJSON || t == "application/json" || t == "*/*"
				acceptsStream = acceptsStream || t == "text/event-stream" || t == "*/*"
			}
		}
		if !acceptsStream || !acceptsJSON {
			w.WriteHeader(400)
			return
		}
		data, err := io.ReadAll(r.Body)
		if err != nil {
			w.WriteHeader(413)
			return
		}
		response := C.zentrale_tool_request(server, borrow(catalog), r.Header.Get("MCP-Protocol-Version"), borrow(data))
		defer C.zentrale_free(response.body)
		body := C.GoString(response.body)
		if response.tool != nil {
			defer C.zentrale_free(response.tool)
			var call struct {
				ID        json.RawMessage
				Arguments map[string]any
			}
			if json.Unmarshal([]byte(body), &call) != nil || r.Context().Err() != nil {
				w.WriteHeader(400)
				return
			}
			result, failure := run(r.Context(), C.GoString(response.tool), call.Arguments)
			if failure != nil {
				result = failure.Error()
			}
			contents, err := json.Marshal(result)
			if err != nil {
				w.WriteHeader(500)
				return
			}
			reply := C.zentrale_tool_result(borrow(call.ID), borrow(contents), C.bool(failure != nil))
			defer C.zentrale_free(reply)
			body = C.GoString(reply)
		}
		if body != "" {
			w.Header().Set("Content-Type", "application/json")
		}
		w.WriteHeader(int(response.status))
		_, _ = io.WriteString(w, body)
	})
}
