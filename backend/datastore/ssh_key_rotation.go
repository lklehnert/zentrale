package datastore

import (
	"database/sql"
	"errors"
)

type SSHKeyRotation struct {
	KeyID       int
	Current     []byte
	Replacement []byte
	OldPublic   string
	Routes      string
}

func (i *Instance) SSHKeyRotations() ([]SSHKeyRotation, error) {
	// Legacy SEC1 DER starts with the ASN.1 sequence tag. New keys, including
	// keys explicitly issued for compatibility, are stored in OpenSSH format.
	if i.Closed() {
		return nil, errClosed
	}
	rows, err := i.readDB().Query(`SELECT k.id AS key_id,k.x509_data AS current,
		coalesce(r.replacement,x'') AS replacement,coalesce(r.old_public,'') AS old_public,
		coalesce(r.routes,'') AS routes
		FROM private_ssh_keys k LEFT JOIN ssh_key_rotations r ON r.key_id=k.id
		WHERE substr(k.x509_data,1,1)=x'30' OR r.key_id IS NOT NULL ORDER BY k.id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := make([]SSHKeyRotation, 0)
	for rows.Next() {
		var r SSHKeyRotation
		if err := rows.Scan(&r.KeyID, &r.Current, &r.Replacement, &r.OldPublic, &r.Routes); err != nil {
			return nil, err
		}
		result = append(result, r)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	return result, nil
}

func (i *Instance) StageSSHKeyRotation(id int, current []byte) ([]byte, error) {
	replacement, err := generateSSHKeyData()
	if err != nil {
		return nil, err
	}
	// Reuse a candidate even if a concurrent or interrupted startup staged it.
	var staged []byte
	err = i.db.QueryRow(`INSERT INTO ssh_key_rotations(key_id,replacement)
		SELECT id,? FROM private_ssh_keys WHERE id=? AND x509_data=?
		ON CONFLICT(key_id) DO UPDATE SET replacement=ssh_key_rotations.replacement
		RETURNING replacement`, replacement, id, current).Scan(&staged)
	return staged, err
}

func (i *Instance) ActivateSSHKeyRotation(rotation SSHKeyRotation) error {
	tx, err := i.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`UPDATE ssh_key_rotations SET old_public=?,routes=?
		WHERE key_id=? AND replacement=? AND old_public=''`, rotation.OldPublic, rotation.Routes,
		rotation.KeyID, rotation.Replacement)
	if err := requireRotationUpdate(result, err); err != nil {
		return err
	}
	result, err = tx.Exec(`UPDATE private_ssh_keys SET x509_data=? WHERE id=? AND x509_data=?`,
		rotation.Replacement, rotation.KeyID, rotation.Current)
	if err := requireRotationUpdate(result, err); err != nil {
		return err
	}
	return tx.Commit()
}

func (i *Instance) FinishSSHKeyRotation(rotation SSHKeyRotation) error {
	_, err := i.db.Exec(`DELETE FROM ssh_key_rotations WHERE key_id=? AND replacement=? AND old_public=?`,
		rotation.KeyID, rotation.Replacement, rotation.OldPublic)
	return err
}

func requireRotationUpdate(result sql.Result, err error) error {
	if err != nil {
		return err
	}
	changed, err := result.RowsAffected()
	if err == nil && changed != 1 {
		return errors.New("SSH key rotation changed concurrently")
	}
	return err
}
