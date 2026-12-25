package datastore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/lklehnert/zentrale/domain"
)

// ModelSelection separates permission checks (also used by external
// inference targets) from the requirement to have a discovered model.
type ModelSelection struct {
	Kind, Owner, Denied, Unavailable string
	Model                            domain.LanguageModel
	Initial                          sql.NullString
}

func (i *Instance) ModelSelection(scope string, choice domain.ModelChoice) (ModelSelection, error) {
	var s ModelSelection
	var raw []byte
	err := i.readDB().QueryRow(layout.Choice, choice.ProviderID, choice.ModelID, scope).Scan(
		&s.Kind, &s.Owner, &raw, &s.Denied, &s.Unavailable, &s.Initial)
	if err == nil {
		err = json.Unmarshal(raw, &s.Model)
	}
	return s, err
}

func (s ModelSelection) Access(owner string) error {
	if s.Owner != "" && s.Owner != owner {
		return errors.New("model provider is not available in this conversation")
	}
	if s.Denied != "" {
		return errors.New(s.Denied)
	}
	return nil
}

func (s ModelSelection) Check(owner string) error {
	if err := s.Access(owner); err != nil {
		return err
	}
	if s.Unavailable != "" {
		return errors.New(s.Unavailable)
	}
	return nil
}

func (s ModelSelection) Reasoning(choice domain.ModelChoice, role string) (domain.ModelChoice, error) {
	return domain.SelectReasoning(s.Kind, s.Model, choice, role, s.Initial.String, s.Initial.Valid)
}

// Check a complete allowlist in one snapshot under the configuration lock.
// No credentials or catalog payloads leave SQLite.
func (i *Instance) CheckModels(provider string, ids []string) error {
	encoded, err := json.Marshal(ids)
	if err != nil {
		return err
	}
	var unknown sql.NullString
	if err := i.readDB().QueryRow(layout.CheckModels, provider, string(encoded)).Scan(&unknown); err != nil {
		return err
	}
	if unknown.Valid {
		return fmt.Errorf("model %q is not in the provider catalog", unknown.String)
	}
	return nil
}

// Read defaults and ordered releases from one snapshot. Configured with no
// rows is an explicit revocation and must survive a restart.
func (i *Instance) ModelPolicy(scope string) (domain.ModelPresetPolicy, error) {
	policy := domain.ModelPresetPolicy{Presets: []domain.ModelChoice{}}
	var defaults, presets []byte
	err := i.readDB().QueryRow(`SELECT configured,defaults,
        (SELECT json_group_array(json_object(
            'providerId',provider_id,'modelId',model_id,'reasoningLevel',default_effort) ORDER BY position)
        FROM model_releases WHERE scope=p.scope)
        FROM model_policies p WHERE scope=?`, scope).Scan(&policy.Configured, &defaults, &presets)
	if errors.Is(err, sql.ErrNoRows) {
		return policy, nil
	}
	if err == nil {
		err = json.Unmarshal(defaults, &policy.Defaults)
	}
	if err == nil {
		err = json.Unmarshal(presets, &policy.Presets)
	}
	return policy, err
}

func (i *Instance) SaveModelPolicy(scope string, policy domain.ModelPresetPolicy) error {
	tx, err := i.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := writePolicy(tx, scope, policy); err != nil {
		return err
	}
	return tx.Commit()
}

func writePolicy(tx *sql.Tx, scope string, policy domain.ModelPresetPolicy) error {
	defaults, err := json.Marshal(policy.Defaults)
	if err != nil {
		return err
	}
	if _, err = tx.Exec(`INSERT INTO model_policies(scope,configured,defaults) VALUES(?,?,?)
        ON CONFLICT(scope) DO UPDATE SET configured=excluded.configured,defaults=excluded.defaults`,
		scope, policy.Configured, string(defaults)); err != nil {
		return err
	}
	if _, err = tx.Exec("DELETE FROM model_releases WHERE scope=?", scope); err != nil {
		return err
	}
	stmt, err := tx.Prepare("INSERT INTO model_releases(scope,position,provider_id,model_id,default_effort) VALUES(?,?,?,?,?)")
	if err != nil {
		return err
	}
	defer stmt.Close()
	for pos, m := range policy.Presets {
		if _, err := stmt.Exec(scope, pos, m.ProviderID, m.ModelID, m.ReasoningLevel); err != nil {
			return err
		}
	}
	return nil
}

// Run only in the unpublished destination. Use the same Rust merge rules as
// the editor, preserving the original bytes even for duplicate effort grants.
func (i *Instance) importGrants(ctx context.Context) error {
	tx, err := i.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.ExecContext(ctx, layout.ImportGrants); err != nil {
		return err
	}
	for _, scope := range []string{"chat", "project"} {
		key := "model_presets:" + scope
		var raw string
		err := tx.QueryRow("SELECT value FROM imported_settings WHERE name=?", key).Scan(&raw)
		if errors.Is(err, sql.ErrNoRows) {
			continue
		}
		if err != nil {
			return err
		}
		var policy domain.ModelPresetPolicy
		if raw != "" {
			policy, err = domain.ReleasePolicy(raw, "", false, false)
			if err != nil {
				return err
			}
		}
		if err := writePolicy(tx, scope, policy); err != nil {
			return err
		}
	}
	return tx.Commit()
}
