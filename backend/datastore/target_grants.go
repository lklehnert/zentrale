package datastore

import (
	"context"
	"encoding/json"
	"errors"
	"slices"

	"github.com/lklehnert/zentrale/domain"
)

const isGranted = `EXISTS(SELECT 1 FROM target_grants g WHERE g.user_id=?1 AND g.kind=t.kind AND g.target_id=t.id)`

// The picker and the execution boundary consult the same inventory and grants.
func (i *Instance) TargetAccess(user, kind, id string) (owner string, granted bool, err error) {
	err = i.readDB().QueryRow(`SELECT coalesce(owner_id,''),`+isGranted+` FROM execution_targets t WHERE kind=?2 AND id=?3`, user, kind, id).Scan(&owner, &granted)
	return
}

type TargetRow struct {
	domain.Machine
	Kind     string
	Granted  bool
	Machines []domain.Machine
}

// Only the fields required for placement leave SQLite. Pool credentials,
// hosts, SSH routes and private key identifiers are never part of the list.
func (i *Instance) TargetInventory(ctx context.Context, user string) ([]TargetRow, error) {
	const query = `SELECT json_object(
		'kind',kind,'id',id,'name',data->>'name','ownerId',data->>'ownerId',
		'granted',json(iif(` + isGranted + `,'true','false')),'sandbox',data->>'sandbox',
		'microVMCommand',data->>'microVMCommand',
		'machines',json((SELECT json_group_array(json_object(
			'id',m.value->>'id','jumpHostOnly',m.value->'jumpHostOnly',
			'sandbox',m.value->>'sandbox','microVMCommand',m.value->>'microVMCommand'
		)) FROM json_each(t.data,'$.machines') m WHERE m.type='object')))
		FROM execution_targets t WHERE coalesce(owner_id,'') IN ('',?1)
		ORDER BY kind,created_at,id`
	return queryResourceRows[TargetRow](ctx, i, query, user)
}

func (i *Instance) TargetGrants(user string) ([]string, error) {
	return queryIDs(i.readDB().Query("SELECT kind||':'||target_id FROM target_grants WHERE user_id=? ORDER BY kind,target_id", user))
}

// Validate and replace the entire selection in one transaction. A target
// disappearing during an edit must not silently revoke unrelated grants.
func (i *Instance) SaveTargetGrants(user string, grants []string) error {
	grants = slices.Clone(grants)
	slices.Sort(grants)
	grants = slices.Compact(grants)
	tx, err := i.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	var exists bool
	if err := tx.QueryRow("SELECT EXISTS(SELECT 1 FROM users WHERE id=?)", user).Scan(&exists); err != nil {
		return err
	}
	if !exists {
		return errors.New("unknown account")
	}
	if _, err := tx.Exec("DELETE FROM target_grants WHERE user_id=?", user); err != nil {
		return err
	}
	if len(grants) > 0 {
		raw, err := json.Marshal(grants)
		if err != nil {
			return err
		}
		result, err := tx.Exec(`INSERT INTO target_grants(user_id,kind,target_id)
            SELECT ?,t.kind,t.id FROM json_each(?) g JOIN execution_targets t
            ON t.kind=substr(g.value,1,instr(g.value,':')-1) AND t.id=substr(g.value,instr(g.value,':')+1)
            WHERE coalesce(t.owner_id,'')=''`, user, string(raw))
		if err != nil {
			return err
		}
		n, err := result.RowsAffected()
		if err != nil {
			return err
		}
		if n != int64(len(grants)) {
			return errors.New("unknown machine or pool")
		}
	}
	return tx.Commit()
}
