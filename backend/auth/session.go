package auth

/*
#cgo LDFLAGS: ${SRCDIR}/../agent/libzentrale_engine.a
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
char *zentrale_username(_GoString_);
char *zentrale_oidc_name(_GoString_,_GoString_,_GoString_);
char *zentrale_account(_GoString_,bool,_GoString_,size_t,char **);
char *zentrale_password_hash(_GoString_, const unsigned char *);
bool zentrale_password_valid(_GoString_);
bool zentrale_password_verify(_GoString_, _GoString_);
long long zentrale_session_ttl(bool);
char *zentrale_session_issue(const unsigned char *,const unsigned char *,_GoString_,long long,bool);
char *zentrale_session_subject(const unsigned char *,_GoString_,long long);
void zentrale_free(char *);
*/
import "C"

import (
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

func NormalizeUsername(value string) (string, error) {
	raw := C.zentrale_username(value)
	if raw == nil {
		return "", errors.New("username must contain 1–64 letters, numbers, dots, dashes or underscores, starting with a letter or number")
	}
	defer C.zentrale_free(raw)
	return C.GoString(raw), nil
}

func oidcDisplayName(name, username, fallback string) string {
	raw := C.zentrale_oidc_name(name, username, fallback)
	defer C.zentrale_free(raw)
	return C.GoString(raw)
}

func normalizeAccount(user *domain.User, oidc bool, subject string, passwordBytes int) error {
	data, err := json.Marshal(user)
	if err != nil {
		return errors.New("limits must be nonnegative finite numbers")
	}
	var failure *C.char
	raw := C.zentrale_account(string(data), C.bool(oidc), subject, C.size_t(passwordBytes), &failure)
	if raw == nil {
		defer C.zentrale_free(failure)
		return errors.New(C.GoString(failure))
	}
	defer C.zentrale_free(raw)
	var normalized domain.User
	if err := json.Unmarshal([]byte(C.GoString(raw)), &normalized); err != nil {
		return err
	}
	user.Username, user.Name, user.Role = normalized.Username, normalized.Name, normalized.Role
	return nil
}

func Hash(password string) (string, error) {
	var salt [16]byte
	if _, err := rand.Read(salt[:]); err != nil {
		return "", err
	}
	raw := C.zentrale_password_hash(password, (*C.uchar)(&salt[0]))
	if raw == nil {
		return "", errors.New("password must contain 10–1024 bytes")
	}
	defer C.zentrale_free(raw)
	return C.GoString(raw), nil
}

func validHash(encoded string) bool {
	return bool(C.zentrale_password_valid(encoded))
}

func Verify(encoded, password string) bool {
	return bool(C.zentrale_password_verify(encoded, password))
}

func newSessionService(store *datastore.Instance, issuer string) (*Service, error) {
	key, err := store.SessionSigningKey()
	if err != nil {
		return nil, fmt.Errorf("load session signing key: %w", err)
	}
	if len(key) != 32 {
		return nil, errors.New("invalid session signing key length")
	}

	return &Service{Store: store, OIDCIssuer: issuer, sessionKey: (*[32]byte)(key), attempts: make(map[string][]time.Time)}, nil
}

func (s *Service) SessionLifetime() time.Duration {
	return time.Duration(C.zentrale_session_ttl(C.bool(s.OIDCIssuer != ""))) * time.Second
}

func (s *Service) createSession(account datastore.Account) (string, error) {
	var nonce [32]byte
	if _, err := rand.Read(nonce[:]); err != nil {
		return "", err
	}
	now := time.Now().UTC().Truncate(time.Second)
	if s.sessionKey == nil {
		return "", errors.New("missing session signing key")
	}
	raw := C.zentrale_session_issue((*C.uchar)(&s.sessionKey[0]), (*C.uchar)(&nonce[0]), account.ID, C.longlong(now.Unix()), C.bool(s.OIDCIssuer != ""))
	if raw == nil {
		return "", errors.New("cannot issue session")
	}
	defer C.zentrale_free(raw)
	token := C.GoString(raw)
	if err := s.Store.CreateUserSession(TokenHash(token), account, now.Add(s.SessionLifetime())); err != nil {
		return "", err
	}
	return token, nil
}

func (s *Service) Valid(token string) bool {
	_, valid := s.User(token)
	return valid
}

func (s *Service) User(token string) (domain.User, bool) {
	user, receipt := s.Session(token)
	return user, receipt != ""
}

// Session binds both the request user and browser callbacks to a single
// validated receipt. Neither identity is available after revocation.
func (s *Service) Session(token string) (domain.User, string) {
	if token == "" || s.sessionKey == nil {
		return domain.User{}, ""
	}
	raw := C.zentrale_session_subject((*C.uchar)(&s.sessionKey[0]), token, C.longlong(time.Now().Unix()))
	if raw == nil {
		return domain.User{}, ""
	}
	defer C.zentrale_free(raw)
	// Read current account state from the database. Signed sessions are still
	// revoked on logout, administrator action or account disablement.
	receipt := TokenHash(token)
	user, err := s.Store.SessionUser(receipt, s.OIDCIssuer, C.GoString(raw))
	if err != nil {
		return domain.User{}, ""
	}
	return user, receipt
}

func (s *Service) Logout(token string) error {
	return s.Store.DeleteUserSession(TokenHash(token))
}
