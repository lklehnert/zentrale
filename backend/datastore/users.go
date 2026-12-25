package datastore

import (
	"database/sql"
	"errors"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

type Account struct {
	domain.User
	PasswordHash string
	OIDCIssuer   string
	OIDCSubject  string
}

func scanUser(s interface{ Scan(...any) error }, user *domain.User, suffix ...any) error {
	fields := []any{&user.ID, &user.Username, &user.Name, &user.Role, &user.Disabled,
		&user.MonthlyTokenLimit, &user.MonthlyCostLimit}
	return s.Scan(append(fields, suffix...)...)
}

func (instance *Instance) userAccount(query string, args ...any) (Account, error) {
	var account Account
	row := instance.readDB().QueryRow(query, args...)
	err := scanUser(row, &account.User, &account.PasswordHash, &account.OIDCIssuer, &account.OIDCSubject)
	return account, err
}

// Chat tools need an active public identity only. Resolve ownership and
// disabled state in the same snapshot without loading authentication fields.
func (instance *Instance) ActiveChatOwner(chatID string) (domain.User, error) {
	var owner domain.User
	row := instance.readDB().QueryRow(layout.Account.ChatOwner, chatID)
	err := scanUser(row, &owner)
	return owner, err
}

func (instance *Instance) UserAccount(id string) (Account, error) {
	return instance.userAccount(layout.Account.ByID, id)
}

func (instance *Instance) AccountByUsername(username string) (Account, error) {
	return instance.userAccount(layout.Account.ByName, username)
}

func (instance *Instance) PasswordAccount(username string) (Account, error) {
	return instance.userAccount(layout.Account.Password, username)
}

func (instance *Instance) OIDCAccount(issuer, subject string) (Account, error) {
	return instance.userAccount(layout.Account.OIDC, issuer, subject)
}

func (instance *Instance) Users() ([]domain.User, error) {
	rows, err := instance.readDB().Query(layout.Account.List)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	users := []domain.User{}
	for rows.Next() {
		var user domain.User
		if err := scanUser(rows, &user); err != nil {
			return nil, err
		}
		users = append(users, user)
	}
	return users, rows.Err()
}

func (instance *Instance) HasUsers() (bool, error) {
	var exists bool
	err := instance.readDB().QueryRow(layout.Account.HasUsers).Scan(&exists)
	return exists, err
}

// BootstrapAccount makes first-admin selection atomic across concurrent callbacks.
func (instance *Instance) BootstrapAccount(account Account, commitIdentity string) (bool, error) {
	tx, err := instance.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()

	var id string
	err = tx.QueryRow(layout.Account.First, accountValues(account)...).Scan(&id)
	if errors.Is(err, sql.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, err
	}

	if commitIdentity != "" {
		_, err := tx.Exec(`INSERT INTO settings VALUES ('commit_identity',?)
			ON CONFLICT(name) DO UPDATE SET value=excluded.value`, commitIdentity)
		if err != nil {
			return false, err
		}
	}
	return true, tx.Commit()
}

func accountValues(account Account) []any {
	return []any{account.ID, account.Username, account.Name, account.Role, account.Disabled,
		account.MonthlyTokenLimit, account.MonthlyCostLimit,
		account.PasswordHash, account.OIDCIssuer, account.OIDCSubject}
}

func (instance *Instance) InsertAccount(account Account) error {
	_, err := instance.db.Exec(layout.Account.Insert,
		accountValues(account)...)
	return err
}

// RegisterOIDCAccount chooses the username in the insert so concurrent
// registrations cannot both claim it. The issuer and subject identify the user.
func (instance *Instance) RegisterOIDCAccount(account Account, preferredUsername string) (Account, error) {
	_, err := instance.db.Exec(layout.Account.Register, append(accountValues(account), preferredUsername, domain.InitialUserID)...)
	if err != nil {
		return Account{}, err
	}
	return instance.OIDCAccount(account.OIDCIssuer, account.OIDCSubject)
}

// The database protects the first administrator and revokes receipts in the
// same write as a password or identity change, including account disablement.
func (instance *Instance) UpdateAccount(account Account) error {
	var id string
	return instance.db.QueryRow(layout.Account.Update, accountValues(account)...).Scan(&id)
}

// Bind admission to the same credential that was just verified, even if a
// concurrent password reset committed between verification and issuance.
func (instance *Instance) CreateUserSession(tokenHash string, account Account, expires time.Time) error {
	if _, err := instance.db.Exec(layout.Account.Expire); err != nil {
		return err
	}
	var id string
	return instance.db.QueryRow(layout.Account.Issue, tokenHash, account.ID, expires, account.PasswordHash, account.OIDCIssuer, account.OIDCSubject).Scan(&id)
}

func (instance *Instance) SessionUser(tokenHash, issuer, subject string) (domain.User, error) {
	var user domain.User
	err := scanUser(instance.readDB().QueryRow(layout.Account.Session, tokenHash, issuer, subject), &user)
	return user, err
}

// UserSessionValid lets browser connection flows recheck the initiating
// account after the round trip to their external provider.
func (instance *Instance) UserSessionValid(tokenHash string) (bool, error) {
	var valid bool
	err := instance.readDB().QueryRow(layout.Account.Valid, tokenHash).Scan(&valid)
	return valid, err
}

func (instance *Instance) DeleteUserSession(tokenHash string) error {
	_, err := instance.db.Exec(layout.Account.Logout, tokenHash)
	return err
}
