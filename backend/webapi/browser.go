package webapi

/*
#cgo LDFLAGS: ${SRCDIR}/../agent/libzentrale_engine.a
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
typedef struct { const char *ptr; size_t len; } Text;
typedef enum { Missing, Invalid, Redirect, Entry, File, Gzip, Inflate } Body;
typedef struct { Body body; bool office, vary; char *path, *policy, *cache, *mime; } Reply;
Text zentrale_endpoint(Text, Text, bool);
Reply zentrale_route(Text, Text, Text, Text);
void zentrale_release(Reply);
static Text view(_GoString_ s) { return (Text){_GoStringPtr(s), _GoStringLen(s)}; }
static Text endpoint(_GoString_ method, _GoString_ path, bool oidc) {
    return zentrale_endpoint(view(method), view(path), oidc);
}
static Reply route(_GoString_ root, _GoString_ path, _GoString_ host, _GoString_ encoding) {
    return zentrale_route(view(root), view(path), view(host), view(encoding));
}
*/
import "C"

import (
	"compress/gzip"
	"io"
	"mime"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
)

func endpoint(method, path string, oidc bool) string {
	name := C.endpoint(method, path, C.bool(oidc))
	return C.GoStringN(name.ptr, C.int(name.len))
}

// Rust selects the response. Stream it through the same HTTP connection as
// the authenticated API, with no second listener or internal proxy.
func (server *Server) browser(w http.ResponseWriter, r *http.Request) error {
	host := r.Host
	if server.Origin != "" {
		if origin, err := url.Parse(server.Origin); err == nil && origin.Host != "" {
			host = origin.Host
		}
	}
	encoding := r.Header.Get("Accept-Encoding")
	if r.Header.Get("Range") != "" {
		encoding = ""
	}
	reply := C.route(server.Frontend, r.URL.Path, host, encoding)
	defer C.zentrale_release(reply)
	switch reply.body {
	case C.Missing:
		return reject(http.StatusNotFound)
	case C.Invalid:
		return reject(http.StatusBadRequest)
	case C.Redirect:
		return redirect(w, http.StatusTemporaryRedirect, "/app/")
	case C.Entry:
		if server.OIDC != nil && !server.Auth.Valid(server.token(r)) {
			return server.startOIDC(w, r)
		}
	}
	headers := w.Header()
	for key, value := range map[string]*C.char{
		"Cache-Control": reply.cache, "Content-Type": reply.mime, "Content-Security-Policy": reply.policy,
	} {
		if s := C.GoString(value); s != "" {
			headers.Set(key, s)
		}
	}
	if reply.office {
		headers.Set("Access-Control-Allow-Origin", "*")
		headers.Set("Referrer-Policy", "no-referrer")
	}
	if reply.vary {
		headers.Add("Vary", "Accept-Encoding")
	}
	filename := C.GoString(reply.path)
	switch reply.body {
	case C.Gzip:
		headers.Set("Content-Encoding", "gzip")
		headers.Set("Content-Type", mime.TypeByExtension(filepath.Ext(filename)))
		filename += ".gz"
	case C.Inflate:
		file, err := os.Open(filename + ".gz")
		if err != nil {
			return reject(http.StatusNotFound)
		}
		defer file.Close()
		reader, err := gzip.NewReader(file)
		if err != nil {
			return err
		}
		defer reader.Close()
		headers.Set("Content-Type", mime.TypeByExtension(filepath.Ext(filename)))
		_, _ = io.Copy(w, reader)
		return nil
	}
	file, err := os.Open(filename)
	if err != nil {
		return reject(http.StatusNotFound)
	}
	defer file.Close()
	info, err := file.Stat()
	if err != nil || !info.Mode().IsRegular() {
		return reject(http.StatusNotFound)
	}
	http.ServeContent(w, r, info.Name(), info.ModTime(), file)
	return nil
}
