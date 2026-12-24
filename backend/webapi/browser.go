package webapi

/*
#cgo LDFLAGS: ${SRCDIR}/../agent/libzentrale_engine.a
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
typedef struct { const char *ptr; size_t len; } Text;
typedef enum { Missing, Invalid, Redirect, Entry, File, Gzip, Inflate } Body;
typedef struct { Body body; bool office, vary; char *path, *policy, *cache, *mime; } Reply;
Reply zentrale_route(Text, Text, Text, Text);
void zentrale_release(Reply);
static Text view(_GoString_ s) { return (Text){_GoStringPtr(s), _GoStringLen(s)}; }
static Reply route(_GoString_ root, _GoString_ path, _GoString_ host, _GoString_ encoding) {
    return zentrale_route(view(root), view(path), view(host), view(encoding));
}
*/
import "C"

import (
	"compress/gzip"
	"mime"
	"net/http"
	"net/url"
	"os"
	"path/filepath"

	"github.com/labstack/echo/v4"
)

// Rust selects the response. Stream it through the same HTTP connection as
// the authenticated API, with no second listener or internal proxy.
func (server *Server) browser(c echo.Context) error {
	r := c.Request()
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
		return echo.ErrNotFound
	case C.Invalid:
		return echo.ErrBadRequest
	case C.Redirect:
		return c.Redirect(http.StatusTemporaryRedirect, "/app/")
	case C.Entry:
		if server.OIDC != nil && !server.Auth.Valid(server.token(r)) {
			return server.startOIDC(c)
		}
	}
	headers := c.Response().Header()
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
		return c.File(filename + ".gz")
	case C.Inflate:
		file, err := os.Open(filename + ".gz")
		if err != nil {
			return echo.ErrNotFound
		}
		defer file.Close()
		reader, err := gzip.NewReader(file)
		if err != nil {
			return err
		}
		defer reader.Close()
		return c.Stream(http.StatusOK, mime.TypeByExtension(filepath.Ext(filename)), reader)
	}
	return c.File(filename)
}
