package webapi

import (
	"encoding/json"
	"net/http"
	"strings"

	"github.com/graphql-go/graphql"
)

// The native router selects the handler and checks the method and arity.
// Pass only the path parameters that the operation actually accepts.
func (server *Server) dispatch(w http.ResponseWriter, r *http.Request, schema graphql.Schema) error {
	h := w.Header()
	h.Set("X-Content-Type-Options", "nosniff")
	h.Set("Referrer-Policy", "same-origin")
	h.Set("X-Frame-Options", "SAMEORIGIN")
	op := endpoint(r.Method, r.URL.Path, server.OIDC != nil)
	callback := strings.HasSuffix(r.URL.Path, "/oauth/callback")
	if op != "browser" || callback {
		h.Set("Cache-Control", "no-store")
	}
	if callback {
		h.Set("Referrer-Policy", "no-referrer")
	}
	switch op {
	case "browser":
		return server.browser(w, r)
	case "graphql":
		return server.graph(w, r, schema)
	case "events":
		return server.events(w, r, schema)
	case "private":
		return server.privateChat(w, r)
	case "signin":
		return server.signIn(w, r)
	case "callback":
		return server.callback(w, r)
	case "upload":
		return server.uploadShortChatDocument(w, r)
	}
	var path [5]string
	copy(path[:], strings.SplitN(strings.TrimPrefix(r.URL.Path, "/"), "/", 5))
	id := path[1]
	switch op {
	case "attachment":
		return server.attachment(w, r, id, path[2])
	case "document":
		return server.downloadShortChatDocument(w, r, id)
	case "export":
		return server.transcriptExport(w, r, id)
	case "changes":
		return server.workspaceChanges(w, r, id)
	case "ssh":
		return server.agentSSHAccess(w, r, id)
	case "terminal":
		return server.terminal(w, r, id, r.URL.Query().Get("agent"))
	case "chat-terminal":
		return server.terminal(w, r, "", path[2])
	case "side":
		return server.side(w, r, id)
	case "file":
		return server.workspaceFile(w, r, id, r.URL.Query().Get("agent"))
	case "chat-file":
		return server.workspaceFile(w, r, "", path[2])
	case "editor", "preview":
		return server.withEnvironment(r, id, func(r *http.Request) error {
			if op == "editor" {
				return server.ide(w, r, id, path[2])
			}
			return server.preview(w, r, id, path[2], path[3], path[4])
		})
	}
	return reject(http.StatusNotFound)
}

type httpFailure struct {
	code    int
	message string
}

func (e httpFailure) Error() string { return e.message }

func reject(code int, detail ...string) error {
	message := http.StatusText(code)
	if len(detail) > 0 {
		message = detail[0]
	}
	return httpFailure{code, message}
}

func writeJSON(w http.ResponseWriter, code int, v any) error {
	// Finish serialization before committing a status. An internal
	// encoding failure must never send an empty success response.
	data, err := json.Marshal(v)
	if err != nil {
		return err
	}
	return writeBody(w, code, "application/json; charset=UTF-8", data)
}

func writeBody(w http.ResponseWriter, code int, kind string, body []byte) error {
	w.Header().Set("Content-Type", kind)
	w.WriteHeader(code)
	_, _ = w.Write(body)
	return nil
}

func redirect(w http.ResponseWriter, code int, target string) error {
	w.Header().Set("Location", target)
	w.WriteHeader(code)
	return nil
}
