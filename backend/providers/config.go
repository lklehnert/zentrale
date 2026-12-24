package providers

/*
#cgo LDFLAGS: ${SRCDIR}/../agent/libzentrale_engine.a
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
typedef struct { const char *ptr; size_t len; } ProfileText;
typedef struct { ProfileText auth,billing,url,error; } ProviderDefaults;
ProviderDefaults zentrale_provider_defaults(_GoString_,_GoString_,_GoString_,_GoString_,_GoString_,_GoString_,_GoString_,bool);
char *zentrale_provider_catalog(void);
char *zentrale_catalog(_GoString_,_GoString_,_GoString_,_GoString_,bool);
unsigned char zentrale_provider_transport(_GoString_);
bool zentrale_confidential_host(_GoString_);
void zentrale_free(char *);
*/
import "C"

import (
	"encoding/json"
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

func Kinds() ([]map[string]any, error) {
	list := C.zentrale_provider_catalog()
	defer C.zentrale_free(list)
	var v []map[string]any
	err := json.Unmarshal([]byte(C.GoString(list)), &v)
	return v, err
}

func UsesChatBridge(kind string) bool    { return C.zentrale_provider_transport(kind) != 0 }
func EncryptedProvider(kind string) bool { return C.zentrale_provider_transport(kind) == 2 }
func confidentialHost(host string) bool  { return bool(C.zentrale_confidential_host(host)) }

func applyDefaults(cfg *domain.Provider) error {
	d := C.zentrale_provider_defaults(cfg.Kind, cfg.AuthMode, cfg.BillingMode, cfg.ResponsesTransport, cfg.BaseURL, cfg.OAuthClientID, cfg.OAuthProjectID, C.bool(cfg.OAuth != nil))
	value := func(text C.ProfileText) string { return C.GoStringN(text.ptr, C.int(text.len)) }
	if d.error.len != 0 {
		return errors.New(value(d.error))
	}
	cfg.AuthMode, cfg.BillingMode = value(d.auth), value(d.billing)
	if cfg.BaseURL == "" {
		cfg.BaseURL = value(d.url)
	}
	return nil
}

type catalogPage struct {
	Next, Cursor string
	Models       []domain.LanguageModel
}

// The request host keeps the keys. Only the public account ID, provider
// kind, authentication method and one bounded response cross this boundary.
func catalog(p domain.Provider, body []byte) (catalogPage, error) {
	var page catalogPage
	raw := C.zentrale_catalog(p.Kind, p.AuthMode, p.ID, string(body), C.bool(body == nil))
	if raw == nil {
		return page, errors.New("invalid or incomplete model catalog")
	}
	defer C.zentrale_free(raw)
	err := json.Unmarshal([]byte(C.GoString(raw)), &page)
	return page, err
}
