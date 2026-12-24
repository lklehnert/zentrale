package datastore

import (
	"database/sql"
	"encoding/json"
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

type storedPool struct {
	domain.Pool
	YAML string `json:"configurationYaml,omitempty"`
}

func (instance *Instance) LoadPoolConfiguration(id string) (domain.Pool, string, error) {
	var pool storedPool
	err := instance.Load("pool", id, &pool)
	return pool.Pool, pool.YAML, err
}

// SaveManagedPool commits the pool and its automatically allocated SSH identity
// together. Callers supply topology, never a key identifier. Existing identities
// remain stable when members are added, removed or reordered.
func (instance *Instance) SaveManagedPool(pool domain.Pool) (domain.Pool, error) {
	return instance.SaveManagedPoolConfiguration(pool, "")
}

func (instance *Instance) SaveManagedPoolConfiguration(pool domain.Pool, configuration string) (domain.Pool, error) {
	if instance == nil || instance.Closed() {
		return pool, errClosed
	}

	if pool.KeyID != 0 {
		return pool, errors.New("pool SSH keys are managed automatically")
	}

	for _, machine := range pool.Machines {
		if machine.KeyID != 0 {
			return pool, errors.New("pool SSH keys are managed automatically")
		}
	}

	pool.Machines = append([]domain.Machine(nil), pool.Machines...)
	tx, err := instance.db.Begin()
	if err != nil {
		return pool, err
	}
	defer tx.Rollback()

	var previous domain.Pool
	var data string
	err = tx.QueryRow(`SELECT data FROM targets WHERE kind='pool' AND id=?`, pool.ID).Scan(&data)
	if err == nil {
		if err := json.Unmarshal([]byte(data), &previous); err != nil {
			return pool, err
		}
		if previous.OwnerID != pool.OwnerID {
			return pool, errors.New("pool belongs to another resource scope")
		}
	} else if !errors.Is(err, sql.ErrNoRows) {
		return pool, err
	}

	usages, err := keyUsages(tx)
	if err != nil {
		return pool, err
	}

	keyID := previous.KeyID
	if keyID == 0 && len(previous.Machines) > 0 {
		return pool, errors.New("pool has no managed SSH identity; unsupported development configuration")
	}

	for _, machine := range previous.Machines {
		if machine.KeyID != keyID {
			return pool, errors.New("pool contains a separate member SSH identity; unsupported development configuration")
		}
	}

	if keyID > 0 {
		var purpose, purposeID, owner string
		if err := tx.QueryRow(`SELECT k.purpose,k.purpose_id,coalesce(p.owner_id,'')
			FROM private_ssh_keys k LEFT JOIN personal_ssh_keys p ON p.key_id=k.id WHERE k.id=?`, keyID).Scan(&purpose, &purposeID, &owner); err != nil {
			return pool, err
		}

		if purpose != "pool" || purposeID != pool.ID || owner != pool.OwnerID {
			return pool, errors.New("pool SSH key is assigned to another purpose")
		}

		for _, usage := range usages[keyID] {
			if usage.Kind != "pool" || usage.ID != pool.ID {
				return pool, errors.New("pool SSH key is assigned to another purpose")
			}
		}
	} else {
		encoded, err := generateSSHKeyData()
		if err != nil {
			return pool, err
		}

		if err := tx.QueryRow(
			`INSERT INTO private_ssh_keys(x509_data,purpose,purpose_id) VALUES (?,'pool',?) RETURNING id`,
			encoded,
			pool.ID,
		).Scan(&keyID); err != nil {
			return pool, err
		}
		if pool.OwnerID != "" {
			if _, err := tx.Exec(`INSERT INTO personal_ssh_keys(key_id,owner_id) VALUES (?,?)`, keyID, pool.OwnerID); err != nil {
				return pool, err
			}
		}
	}

	pool.KeyID = keyID

	for index := range pool.Machines {
		pool.Machines[index].KeyID = keyID
	}

	encoded, err := json.Marshal(storedPool{Pool: pool, YAML: configuration})
	if err != nil {
		return pool, err
	}

	if _, err := tx.Exec(
		`INSERT INTO targets(kind,id,parent_id,data,created_at) VALUES ('pool',?,'',?,?) ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data`,
		pool.ID,
		string(encoded),
		resourceCreatedAt(),
	); err != nil {
		return pool, err
	}

	return pool, tx.Commit()
}
