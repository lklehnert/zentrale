//go:build cgo

package codexproxy

/*
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
typedef struct { unsigned char web; bool responses, trusted, guarded; } Route;
Route zentrale_provider_route(_GoString_,_GoString_,_GoString_,bool,bool);
*/
import "C"

func (s Session) route() C.Route {
	p := s.Provider
	return C.zentrale_provider_route(p.Kind, p.BaseURL, p.AuthMode, C.bool(s.EnableWeb), C.bool(p.Credential != ""))
}

func (s Session) webProvider() webProvider { return webProvider(s.route().web) }

// ProviderWebTools reports which of the two app tools the session can omit.
func (session Session) ProviderWebTools() (search, fetch bool) {
	native := session.webProvider() != webFallback
	return native, native
}
