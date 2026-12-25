package auth

import (
	"crypto/rand"
	"strings"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

// SaveAccount accepts a complete set of account settings. An empty password
// preserves the existing credential; an OIDC subject is fixed after enrollment.
func (s *Service) SaveAccount(actorID string, user domain.User, password, oidcSubject string) (domain.User, error) {
	s.mu.Lock()
	defer s.mu.Unlock()

	if err := normalizeAccount(&user, s.OIDCIssuer != "", oidcSubject, len(password)); err != nil {
		return domain.User{}, err
	}
	account := datastore.Account{User: user, OIDCIssuer: s.OIDCIssuer, OIDCSubject: oidcSubject}
	creating := user.ID == ""
	if creating {
		account.ID = "user-" + rand.Text()
	}
	if password != "" {
		hash, err := Hash(password)
		if err != nil {
			return domain.User{}, err
		}
		account.PasswordHash = hash
	}
	return account.User, s.Store.SaveAccount(actorID, account, creating)
}

func (s *Service) registerOIDCAccount(issuer, subject, username, name string) (datastore.Account, error) {
	preferredUsername, _ := NormalizeUsername(username)
	adminUsername := preferredUsername
	if adminUsername == "" {
		adminUsername = DefaultUsername
	}
	account := initialAccount(adminUsername, "")
	account.Name = oidcDisplayName(name, "", adminUsername)
	account.OIDCIssuer, account.OIDCSubject = issuer, subject

	created, err := s.Store.BootstrapAccount(account, "")
	if err != nil || created {
		return account, err
	}

	id := strings.ToLower(rand.Text())
	fallbackUsername := "oidc-" + id
	account.User = domain.User{
		ID: "user-" + id, Username: fallbackUsername,
		Name: oidcDisplayName(name, username, fallbackUsername), Role: domain.RoleUser,
	}
	return s.Store.RegisterOIDCAccount(account, preferredUsername)
}
