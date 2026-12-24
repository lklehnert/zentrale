package datastore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

var errClosed = errors.New("datastore is closed")
var ErrClosed = errClosed

const resourceTimeLayout = "2006-01-02 15:04:05.000000000+00:00"

// SQLite's built-in clock has millisecond precision; retain insertion ordering
// for fast consecutive history writes and cursor pagination.
func resourceCreatedAt() string {
	return time.Now().UTC().Format(resourceTimeLayout)
}

// Resource queries select only the requested collection, are bounded, and never
// perform a query per nested GraphQL field. Parent indexes serve agent histories.
func (i *Instance) Save(kind, id, parent string, value any) error {
	if i == nil || i.Closed() {
		return errClosed
	}

	if kind == "" || id == "" {
		return errors.New("resource kind and id are required")
	}

	data, err := json.Marshal(value)
	if err != nil {
		return err
	}

	_, err = i.db.Exec(
		`INSERT INTO `+tableFor(kind)+`(kind,id,parent_id,data,created_at) VALUES (?,?,?,?,?) ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data,parent_id=excluded.parent_id`,
		kind,
		id,
		parent,
		string(data),
		resourceCreatedAt(),
	)

	return err
}

func (i *Instance) Load(kind, id string, value any) error {
	return i.LoadFields(kind, id, value, nil)
}

// LoadFields projects in SQL, before decoding or transferring large JSON blobs.
// A nil selection retains Load semantics; an empty selection returns {}.
func (i *Instance) LoadFields(kind, id string, value any, fields []string) error {
	if i == nil || i.Closed() {
		return errClosed
	}

	projection, args := resourceProjection(fields)
	args = append(args, kind, id)
	var data string
	if err := i.readDB().QueryRow(`SELECT `+projection+` FROM `+tableFor(kind)+` WHERE kind=? AND id=?`, args...).Scan(&data); err != nil {
		return err
	}

	return json.Unmarshal([]byte(data), value)
}

func (i *Instance) List(kind string, parent *string, limit, offset int) ([]map[string]any, error) {
	return i.ListFields(kind, parent, limit, offset, nil)
}

func (i *Instance) ListFields(
	kind string,
	parent *string,
	limit, offset int,
	fields []string,
) ([]map[string]any, error) {
	return i.listFields(kind, parent, limit, offset, fields, nil, false)
}

type TargetRow struct {
	domain.Machine
	Kind     string
	Machines []domain.Machine
}

// Only the fields required for placement leave SQLite. Pool credentials,
// hosts, SSH routes and private key identifiers are never part of the list.
func (i *Instance) TargetInventory(ctx context.Context, user string) ([]TargetRow, error) {
	const query = `SELECT json_object(
		'kind',kind,'id',id,'name',data->>'name','ownerId',data->>'ownerId',
		'jumpHostOnly',data->'jumpHostOnly','sandbox',data->>'sandbox',
		'microVMCommand',data->>'microVMCommand',
		'machines',json((SELECT json_group_array(json_object(
			'id',m.value->>'id','jumpHostOnly',m.value->'jumpHostOnly',
			'sandbox',m.value->>'sandbox','microVMCommand',m.value->>'microVMCommand'
		)) FROM json_each(targets.data,'$.machines') m WHERE m.type='object')))
		FROM targets WHERE kind IN ('machine','pool')
		AND coalesce(data->>'ownerId','') IN ('',?)
		ORDER BY kind,created_at,id`
	return queryResourceRows[TargetRow](ctx, i, query, user)
}

func (i *Instance) ScopedResourceFields(kind, ownerID string, includeGlobal bool, limit, offset int, fields []string) ([]map[string]any, error) {
	return i.listFields(kind, nil, limit, offset, fields, &ownerID, includeGlobal)
}

func (i *Instance) listFields(kind string, parent *string, limit, offset int, fields []string, ownerID *string, includeGlobal bool) ([]map[string]any, error) {
	if i == nil || i.Closed() {
		return nil, errClosed
	}

	if limit <= 0 || limit > 500 {
		limit = 100
	}

	if offset < 0 {
		return nil, errors.New("negative offset")
	}

	projection, args := resourceProjection(fields)
	q := `SELECT ` + projection + ` FROM ` + tableFor(kind) + ` WHERE kind=?`
	args = append(args, kind)

	if parent != nil {
		q += ` AND parent_id=?`
		args = append(args, *parent)
	}
	if ownerID != nil {
		if includeGlobal {
			q += ` AND coalesce(json_extract(data,'$.ownerId'),'') IN ('',?)`
		} else {
			q += ` AND coalesce(json_extract(data,'$.ownerId'),'')=?`
		}
		args = append(args, *ownerID)
	}

	q += ` ORDER BY created_at,id LIMIT ? OFFSET ?`
	args = append(args, limit, offset)
	return i.queryResources(q, args...)
}

func (i *Instance) Remove(kind, id string) error {
	if i == nil || i.Closed() {
		return errClosed
	}

	_, err := i.db.Exec(`DELETE FROM `+tableFor(kind)+` WHERE kind=? AND id=?`, kind, id)

	return err
}

func (i *Instance) Setting(name string) (string, error) {
	if i == nil || i.Closed() {
		return "", errClosed
	}

	var v string
	err := i.readDB().QueryRow(`SELECT value FROM settings WHERE name=?`, name).Scan(&v)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}

	return v, err
}

func (i *Instance) SetSetting(name, value string) error {
	if i == nil || i.Closed() {
		return errClosed
	}

	_, err := i.db.Exec(
		`INSERT INTO settings VALUES (?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value`,
		name,
		value,
	)

	return err
}

func (i *Instance) CreateSession(hash string, expires time.Time) error {
	if i == nil || i.Closed() {
		return errClosed
	}

	if _, err := i.db.Exec(`DELETE FROM legacy_sessions WHERE julianday(expires_at) < julianday('now')`); err != nil {
		return err
	}

	_, err := i.db.Exec(`INSERT INTO legacy_sessions VALUES (?,?)`, hash, expires)

	return err
}

func (i *Instance) SessionValid(hash string) (bool, error) {
	if i == nil || i.Closed() {
		return false, errClosed
	}

	var ok bool
	err := i.readDB().QueryRow(`SELECT EXISTS(SELECT 1 FROM legacy_sessions WHERE token_hash=? AND julianday(expires_at)>julianday('now'))`, hash).Scan(&ok)

	return ok, err
}

func (i *Instance) AppendEvent(kind, agentID, data string) (domain.Event, error) {
	var e domain.Event

	if i == nil || i.Closed() {
		return e, errClosed
	}

	err := i.db.QueryRow(
		`INSERT INTO events(type,agent_id,data) VALUES (?,?,?) RETURNING id,type,agent_id,data,created_at`,
		kind,
		agentID,
		data,
	).Scan(
		&e.ID,
		&e.Type,
		&e.AgentID,
		&e.Data,
		&e.CreatedAt,
	)

	return e, err
}

func (i *Instance) LatestEventID() (int64, error) {
	if i == nil || i.Closed() {
		return 0, errClosed
	}

	var id int64
	err := i.readDB().QueryRow(`SELECT COALESCE(MAX(id), 0) FROM events`).Scan(&id)
	return id, err
}

func (i *Instance) Events(after int64, limit int) ([]domain.Event, error) {
	if i == nil || i.Closed() {
		return nil, errClosed
	}

	if limit <= 0 || limit > 500 {
		limit = 200
	}

	rows, err := i.readDB().Query(`SELECT id,type,agent_id,data,created_at FROM events WHERE id>? ORDER BY id LIMIT ?`, after, limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	result := make([]domain.Event, 0)

	for rows.Next() {
		var e domain.Event
		if err := rows.Scan(&e.ID, &e.Type, &e.AgentID, &e.Data, &e.CreatedAt); err != nil {
			return nil, err
		}

		result = append(result, e)
	}

	return result, rows.Err()
}

func (i *Instance) PrivateKey(id int) ([]byte, error) {
	if i == nil || i.Closed() {
		return nil, errClosed
	}

	var data []byte
	err := i.readDB().QueryRow(`SELECT x509_data FROM private_ssh_keys WHERE id=?`, id).Scan(&data)

	return data, err
}

func (i *Instance) TrustedKeys() ([][]byte, error) {
	return i.TrustedKeysFor("")
}

func (i *Instance) TrustedKeysFor(ownerID string) ([][]byte, error) {
	if i == nil || i.Closed() {
		return nil, errClosed
	}

	query := `SELECT x509_data FROM known_ssh_keys`
	var args []any
	if ownerID != "" {
		query = `SELECT x509_data FROM personal_known_ssh_keys WHERE owner_id=?`
		args = append(args, ownerID)
	}
	rows, err := i.readDB().Query(query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	result := make([][]byte, 0)

	for rows.Next() {
		var b []byte
		if err := rows.Scan(&b); err != nil {
			return nil, fmt.Errorf("read host key: %w", err)
		}

		result = append(result, b)
	}

	return result, rows.Err()
}

// DescribeModels joins already-authorized choices by primary key in the
// caller's order. Missing catalog entries must not hide a saved selection.
func (i *Instance) DescribeModels(ctx context.Context, choices []domain.ModelChoice) ([]map[string]any, error) {
	if len(choices) == 0 {
		return []map[string]any{}, nil
	}
	encoded, err := json.Marshal(choices)
	if err != nil {
		return nil, err
	}
	const q = `SELECT json_set(c.value,
		'$.providerName',p.data->>'name','$.providerKind',p.data->>'kind',
		'$.displayName',m.data->>'name','$.reasoningLevels',m.data->'reasoningLevels',
		'$.contextWindow',CASE WHEN m.data->>'contextWindow'>0 THEN m.data->>'contextWindow' END,
		'$.known',m.id IS NOT NULL AND p.id IS NOT NULL)
	FROM json_each(?) c
	LEFT JOIN model_catalog p ON p.kind='provider' AND p.id=c.value->>'providerId' AND c.value->>'modelId'<>''
	LEFT JOIN model_catalog m ON m.kind='model' AND m.id=(c.value->>'providerId')||':'||(c.value->>'modelId')
	ORDER BY c.key`
	rows, err := queryResourceRows[map[string]any](ctx, i, q, string(encoded))
	if err != nil {
		return nil, err
	}
	if len(rows) != len(choices) {
		return nil, errors.New("incomplete model catalog selection")
	}
	for n, row := range rows {
		levels, _ := row["reasoningLevels"].([]any)
		if row["known"] == float64(1) && len(levels) == 0 {
			kind, _ := row["providerKind"].(string)
			row["reasoningLevels"] = domain.ReasoningLevels(kind, choices[n].ModelID)
		}
		delete(row, "known")
	}
	return rows, nil
}

func (i *Instance) ModelMetadataOverrides(providerID string) (map[string]domain.ModelMetadata, error) {
	rows, err := i.readDB().Query(`SELECT id,data FROM model_catalog WHERE kind='model_metadata' AND parent_id=?`, providerID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	overrides := make(map[string]domain.ModelMetadata)
	for rows.Next() {
		var id, encoded string
		if err := rows.Scan(&id, &encoded); err != nil {
			return nil, err
		}
		var metadata domain.ModelMetadata
		if json.Unmarshal([]byte(encoded), &metadata) == nil {
			overrides[id] = metadata
		}
	}
	return overrides, rows.Err()
}

// ReplaceCollection publishes a complete model catalog in one transaction so
// readers never observe a half-refreshed list.
func (i *Instance) ReplaceCollection(kind, parent string, values map[string]any) error {
	if i == nil || i.Closed() {
		return errClosed
	}

	transaction, err := i.db.Begin()
	if err != nil {
		return err
	}
	defer transaction.Rollback()

	if _, err := transaction.Exec(`DELETE FROM `+tableFor(kind)+` WHERE kind=? AND parent_id=?`, kind, parent); err != nil {
		return err
	}

	insert, err := transaction.Prepare(`INSERT INTO ` + tableFor(kind) + `(kind,id,parent_id,data,created_at) VALUES (?,?,?,?,?)`)
	if err != nil {
		return err
	}
	defer insert.Close()

	for id, value := range values {
		encoded, err := json.Marshal(value)
		if err != nil {
			return err
		}

		if _, err := insert.Exec(kind, id, parent, string(encoded), resourceCreatedAt()); err != nil {
			return err
		}
	}

	return transaction.Commit()
}

// Patch updates a resource atomically without replacing unrelated account fields.
func (i *Instance) Patch(kind, id string, fields map[string]any) error {
	if i == nil || i.Closed() {
		return errClosed
	}

	encoded, err := json.Marshal(fields)
	if err != nil {
		return err
	}

	result, err := i.db.Exec(
		`UPDATE `+tableFor(kind)+` SET data=json_patch(data,json(?)) WHERE kind=? AND id=?`,
		string(encoded),
		kind,
		id,
	)
	if err != nil {
		return err
	}

	count, err := result.RowsAffected()
	if err != nil {
		return err
	}

	if count == 0 {
		return sql.ErrNoRows
	}

	return nil
}

// A project collaborator can browse the models already configured in this
// project when the connection belongs to the project owner.
func (i *Instance) SearchProjectModels(providerID, projectID, search string, limit, offset int) ([]map[string]any, error) {
	if i == nil || i.Closed() {
		return nil, errClosed
	}

	if limit < 1 || limit > 500 {
		limit = 100
	}

	if offset < 0 {
		return nil, errors.New("negative offset")
	}

	pattern := "%" + strings.ToLower(search) + "%"
	query := `SELECT data FROM model_catalog
  WHERE kind='model' AND parent_id=?
  AND (lower(json_extract(data,'$.name')) LIKE ? OR lower(json_extract(data,'$.id')) LIKE ?)
  AND NOT EXISTS (
    SELECT 1 FROM model_catalog AS policy
    WHERE policy.kind='model_policy' AND policy.id=model_catalog.parent_id
      AND json_extract(policy.data,'$.restricted')=1
      AND json_extract(model_catalog.data,'$.id') NOT IN (SELECT value FROM json_each(policy.data,'$.models'))
  )`
	args := []any{providerID, pattern, pattern}
	if projectID != "" {
		query += ` AND json_extract(data,'$.id') IN (
			SELECT json_extract(a.data,'$.modelId') FROM conversations AS a
			WHERE a.kind='agent' AND a.parent_id=? AND json_extract(a.data,'$.providerId')=?
		)`
		args = append(args, projectID, providerID)
	}
	return i.queryResources(query+` ORDER BY json_extract(data,'$.name'),id LIMIT ? OFFSET ?`, append(args, limit, offset)...)
}

// Both JSON keys and paths are bound parameters, even though GraphQL validates
// field names first. No client-provided text becomes an SQL identifier.
func resourceProjection(fields []string) (string, []any) {
	if fields == nil {
		return "data", nil
	}
	parts := []string{}
	arguments := []any{}
	seen := map[string]bool{}
	for _, field := range fields {
		if seen[field] {
			continue
		}
		seen[field] = true
		// -> returns JSON text, preserving booleans/nested values. json() marks
		// that value as JSON rather than quoting it inside json_object.
		parts = append(parts, "?,json(data -> ?)")
		arguments = append(arguments, field, "$."+field)
	}
	return "json_object(" + strings.Join(parts, ",") + ")", arguments
}
