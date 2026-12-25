// Package auth implements local or OIDC authentication and revocable sessions.
package auth

import (
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"maps"
	"strings"
	"sync"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

type Service struct {
	Store      *datastore.Instance
	OIDCIssuer string

	mu        sync.Mutex
	attempts  map[string][]time.Time
	nextSweep time.Time

	sessionKey *[32]byte
}

func New(store *datastore.Instance, envHash string) (*Service, error) {
	return NewWithIssuer(store, envHash, "")
}

const DefaultUsername = "admin"

func NewWithIssuer(store *datastore.Instance, envHash, issuer string) (*Service, error) {
	initial, err := store.UserAccount(domain.InitialUserID)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return nil, err
	}
	if err == nil && initial.OIDCIssuer != issuer {
		return nil, errors.New("the configured authentication mode or OpenID Connect issuer does not match the initial administrator")
	}

	legacy, err := store.Setting("login_argon2id")
	if err != nil {
		return nil, err
	}

	if issuer != "" {
		if envHash != "" {
			return nil, errors.New("LOGIN_ARGON2ID cannot be used with OIDC")
		}
		if legacy != "" {
			return nil, errors.New("a legacy password installation cannot be claimed through OIDC")
		}
		return newSessionService(store, issuer)
	}

	if envHash != "" && !validHash(envHash) {
		return nil, errors.New("LOGIN_ARGON2ID: invalid argon2id PHC hash")
	}

	// Existing single-user installations keep the same password. Previously
	// issued anonymous session tokens are deliberately not carried forward.
	if legacy != "" {
		envHash = legacy
	}
	if envHash != "" {
		if _, err := store.BootstrapAccount(initialAccount(DefaultUsername, envHash), ""); err != nil {
			return nil, err
		}
	}

	return newSessionService(store, issuer)
}

func initialAccount(username, passwordHash string) datastore.Account {
	return datastore.Account{User: domain.User{
		ID: domain.InitialUserID, Username: username, Name: username, Role: domain.RoleAdmin,
	}, PasswordHash: passwordHash}
}

func (s *Service) NeedsSetup() (bool, error) {
	if s.OIDCIssuer != "" {
		return false, nil
	}
	exists, err := s.Store.HasUsers()
	return !exists, err
}

func (s *Service) Setup(password string) error {
	return s.setup(DefaultUsername, password, "")
}

func (s *Service) SetupWithIdentity(password string, identity domain.CommitIdentity) error {
	return s.SetupAccount(DefaultUsername, password, identity)
}

func (s *Service) SetupAccount(username, password string, identity domain.CommitIdentity) error {
	identity, err := domain.NormalizeCommitIdentity(identity)
	if err != nil {
		return err
	}

	encoded, err := json.Marshal(identity)
	if err != nil {
		return err
	}

	return s.setup(username, password, string(encoded))
}

func (s *Service) setup(username, password, identity string) error {
	if s.OIDCIssuer != "" {
		return errors.New("password setup is disabled")
	}

	username, err := NormalizeUsername(username)
	if err != nil {
		return err
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	need, err := s.NeedsSetup()
	if err != nil {
		return err
	}

	if !need {
		return errors.New("setup is already complete")
	}

	hash, err := Hash(password)
	if err != nil {
		return err
	}

	ok, err := s.Store.BootstrapAccount(initialAccount(username, hash), identity)
	if err != nil {
		return err
	}

	if !ok {
		return errors.New("setup is already complete")
	}

	return nil
}

func TokenHash(token string) string {
	h := sha256.Sum256([]byte(token))

	return hex.EncodeToString(h[:])
}

func (s *Service) Login(password, client string) (string, error) {
	return s.LoginAccount(DefaultUsername, password, client)
}

// Called under mu. A full table must never reset other clients' live limits.
func (s *Service) allowAttempt(client string, now time.Time) bool {
	const maxClients = 10000
	cutoff := now.Add(-time.Minute)
	if len(s.attempts) >= maxClients && !now.Before(s.nextSweep) {
		maps.DeleteFunc(s.attempts, func(_ string, times []time.Time) bool { return !times[len(times)-1].After(cutoff) })
		s.nextSweep = now.Add(time.Second)
	}
	times := s.attempts[client]
	if times == nil && len(s.attempts) >= maxClients {
		return false
	}
	for len(times) > 0 && !times[0].After(cutoff) {
		times = times[1:]
	}
	if len(times) >= 5 {
		return false
	}
	s.attempts[client] = append(times, now)
	return true
}

func (s *Service) LoginAccount(username, password, client string) (string, error) {
	if s.OIDCIssuer != "" {
		return "", errors.New("password login is disabled")
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	if !s.allowAttempt(client, time.Now()) {
		return "", errors.New("too many login attempts; retry in one minute")
	}
	account, err := s.Store.PasswordAccount(strings.TrimSpace(username))
	if err != nil || account.Disabled || !Verify(account.PasswordHash, password) {
		return "", errors.New("invalid username or password")
	}

	delete(s.attempts, client)
	return s.createSession(account)
}

func (s *Service) LoginOIDC(issuer, subject, username, name string) (string, error) {
	if issuer == "" || issuer != s.OIDCIssuer || subject == "" {
		return "", errors.New("invalid OpenID Connect identity")
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	account, err := s.Store.OIDCAccount(issuer, subject)
	if errors.Is(err, sql.ErrNoRows) {
		account, err = s.registerOIDCAccount(issuer, subject, username, name)
	}
	if err != nil {
		return "", err
	}
	if account.Disabled {
		return "", errors.New("this account is disabled")
	}
	return s.createSession(account)
}
