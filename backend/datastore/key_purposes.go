package datastore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/lklehnert/zentrale/domain"
)

type SSHKeyClaim struct {
	KeyID              int
	Purpose, PurposeID string
}

type SSHKeyUsage struct {
	Kind      string `json:"kind"`
	ID        string `json:"id"`
	Name      string `json:"name"`
	ProjectID string `json:"projectId"`
}

// Listing, key claims, pool updates and deletion use one reference projection.
func keyUsages(db interface {
	Query(string, ...any) (*sql.Rows, error)
}) (map[int][]SSHKeyUsage, error) {
	rows, err := db.Query(layout.KeyUsage)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := map[int][]SSHKeyUsage{}
	for rows.Next() {
		var id int
		var data []byte
		var uses []SSHKeyUsage
		if err := rows.Scan(&id, &data); err != nil {
			return nil, err
		}
		if err := json.Unmarshal(data, &uses); err != nil {
			return nil, err
		}
		result[id] = uses
	}
	return result, rows.Err()
}

func (instance *Instance) SSHKeyUsages() (map[int][]SSHKeyUsage, error) {
	if instance.Closed() {
		return nil, errClosed
	}
	return keyUsages(instance.readDB())
}

// Claim and save together: concurrent allocations cannot share a key, and key
// deletion cannot race a newly saved reference. A key has exactly one purpose.
func (instance *Instance) SaveWithSSHKeys(kind, id, parent string, value any, claims ...SSHKeyClaim) error {
	if instance == nil || instance.Closed() {
		return errClosed
	}

	data, err := json.Marshal(value)
	if err != nil {
		return err
	}

	tx, err := instance.db.BeginTx(context.Background(), nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()

	if kind == "machine" {
		var machine domain.Machine
		if err := json.Unmarshal(data, &machine); err != nil {
			return err
		}
		if machine.JumpHostOnly {
			if err := checkJumpOnlyRole(tx, id); err != nil {
				return err
			}
		}
	}

	if err := claimSSHKeys(tx, claims...); err != nil {
		return err
	}

	if _, err := tx.Exec(
		`INSERT INTO `+tableFor(kind)+`(kind,id,parent_id,data,created_at) VALUES (?,?,?,?,?) ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data,parent_id=excluded.parent_id`,
		kind, id, parent, string(data), resourceCreatedAt(),
	); err != nil {
		return err
	}

	return tx.Commit()
}

func claimSSHKeys(tx *sql.Tx, claims ...SSHKeyClaim) error {
	if len(claims) == 0 {
		return nil
	}
	usages, err := keyUsages(tx)
	if err != nil {
		return err
	}

	claimed := map[int]SSHKeyClaim{}
	for _, claim := range claims {
		if previous, found := claimed[claim.KeyID]; found && previous != claim {
			return errors.New("SSH key cannot have two purposes")
		}

		claimed[claim.KeyID] = claim
		var purpose, owner string
		if err := tx.QueryRow(`SELECT purpose,purpose_id FROM private_ssh_keys WHERE id=?`, claim.KeyID).Scan(&purpose, &owner); err != nil {
			return fmt.Errorf("unknown SSH key: %w", err)
		}

		if len(usages[claim.KeyID]) > 0 &&
			purpose != "" &&
			(purpose != claim.Purpose ||
				owner != claim.PurposeID) {
			return errors.New("SSH key is assigned to another purpose")
		}

		for _, usage := range usages[claim.KeyID] {
			if usage.Kind != claim.Purpose || usage.ID != claim.PurposeID {
				return errors.New("SSH key is already used for another purpose")
			}
		}

		if _, err := tx.Exec(
			`UPDATE private_ssh_keys SET purpose=?,purpose_id=? WHERE id=?`,
			claim.Purpose,
			claim.PurposeID,
			claim.KeyID,
		); err != nil {
			return err
		}
	}

	return nil
}

func (instance *Instance) dropUnusedSSHKey(id int) error {
	if instance == nil || instance.Closed() {
		return errClosed
	}

	tx, err := instance.db.BeginTx(context.Background(), nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()

	usages, err := keyUsages(tx)
	if err != nil {
		return err
	}

	if len(usages[id]) > 0 {
		return errors.New("SSH key is still referenced")
	}

	if _, err := tx.Exec(`DELETE FROM private_ssh_keys WHERE id=?`, id); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM targets WHERE kind='ssh_key_name' AND id=CAST(? AS TEXT)`, id); err != nil {
		return err
	}

	return tx.Commit()
}
