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
	Initial                          string
	Released                         bool
}

func (i *Instance) ModelSelection(conversation bool, choice domain.ModelChoice) (ModelSelection, error) {
	var selection ModelSelection
	var raw []byte
	err := i.readDB().QueryRow(layout.Choice, choice.ProviderID, conversation, choice.ModelID).Scan(&raw)
	if err == nil {
		err = json.Unmarshal(raw, &selection)
	}
	return selection, err
}

func (i *Instance) ModelProviders(ctx context.Context, owner, user, group string) ([]map[string]any, error) {
	return queryResourceRows[map[string]any](ctx, i, layout.ModelProviders, owner, user, group)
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
	return domain.SelectReasoning(s.Kind, s.Model, choice, role, s.Initial, s.Released)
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
func (i *Instance) ModelPolicy() (domain.ModelPresetPolicy, error) {
	policy := domain.ModelPresetPolicy{Presets: []domain.ModelChoice{}}
	var raw []byte
	err := i.readDB().QueryRow("SELECT data FROM release_policy").Scan(&raw)
	if errors.Is(err, sql.ErrNoRows) {
		return policy, nil
	}
	if err == nil {
		err = json.Unmarshal(raw, &policy)
	}
	return policy, err
}

const publishReleases = "INSERT INTO release_policy(data) VALUES(?)"

func (i *Instance) SaveModelPolicy(policy domain.ModelPresetPolicy) error {
	raw, err := json.Marshal(policy)
	if err != nil {
		return err
	}
	_, err = i.db.Exec(publishReleases, string(raw))
	return err
}

func (i *Instance) importGrants(ctx context.Context) error {
	tx, err := i.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.ExecContext(ctx, layout.ImportGrants); err != nil {
		return err
	}
	if err := importReleases(tx, ""); err != nil {
		return err
	}
	return tx.Commit()
}
