package datastore

import (
	"slices"
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

func TestSSHKeyPurposeAndDeletionGuard(t *testing.T) {
	store := newKeyTestInstance(t)
	key, _ := store.GenerateSSHKey()
	machine := domain.Machine{ID: "work", Name: "Work", KeyID: key.ID}
	claim := SSHKeyClaim{KeyID: key.ID, Purpose: "machine", PurposeID: machine.ID}
	if err := store.SaveWithSSHKeys("machine", machine.ID, "", machine, claim); err != nil {
		t.Fatal(err)
	}

	if err := store.DropPrivSSHKey(key.ID); err == nil {
		t.Fatal("used machine key can be deleted")
	}

	other := domain.Source{ID: "repo", Name: "Repo", KeyID: key.ID}
	if err := store.SaveWithSSHKeys(
		"source",
		other.ID,
		"",
		other,
		SSHKeyClaim{
			KeyID:     key.ID,
			Purpose:   "source",
			PurposeID: other.ID,
		},
	); err == nil {
		t.Fatal("machine key can be reused as repo key")
	}

	if err := store.SaveWithSSHKeys("machine", machine.ID, "", machine, claim); err != nil {
		t.Fatal("own purpose rejected", err)
	}

	if err := store.Remove("machine", machine.ID); err != nil {
		t.Fatal(err)
	}

	if err := store.DropPrivSSHKey(key.ID); err != nil {
		t.Fatal(err)
	}
}

func TestPoolCannotAssignOneKeyToTwoMachines(t *testing.T) {
	store := newKeyTestInstance(t)
	key, _ := store.GenerateSSHKey()
	pool := domain.Pool{
		ID: "pool",
		Machines: []domain.Machine{
			{
				ID:    "a",
				KeyID: key.ID,
			},
			{
				ID:    "b",
				KeyID: key.ID,
			},
		},
	}

	err := store.SaveWithSSHKeys("pool", pool.ID, "", pool,
		SSHKeyClaim{KeyID: key.ID, Purpose: "machine", PurposeID: "pool/a"},
		SSHKeyClaim{KeyID: key.ID, Purpose: "machine", PurposeID: "pool/b"})
	if err == nil {
		t.Fatal("pool shared a key between purposes")
	}

	if err := store.DropPrivSSHKey(key.ID); err != nil {
		t.Fatal("rolled-back claim left a reference", err)
	}
}

func TestOneKeyCannotGrandfatherMultiplePurposes(t *testing.T) {
	store := newKeyTestInstance(t)
	key, _ := store.GenerateSSHKey()
	pool := domain.Pool{
		ID: "unmanaged",
		Machines: []domain.Machine{
			{
				ID:    "a",
				KeyID: key.ID,
			},
			{
				ID:    "b",
				KeyID: key.ID,
			},
		},
	}
	if err := store.Save("pool", pool.ID, "", pool); err != nil {
		t.Fatal(err)
	}

	if err := store.SaveWithSSHKeys(
		"pool",
		pool.ID,
		"",
		pool,
		SSHKeyClaim{
			KeyID:     key.ID,
			Purpose:   "machine",
			PurposeID: "unmanaged/a",
		},
		SSHKeyClaim{
			KeyID:     key.ID,
			Purpose:   "machine",
			PurposeID: "unmanaged/b",
		},
	); err == nil {
		t.Fatal("multiple historical purposes were accepted")
	}
}

func TestKeyReferencesUseTheSameSnapshotForDisplayAndDeletion(t *testing.T) {
	store := newKeyTestInstance(t)
	key, err := store.GenerateSSHKeyFor("owner")
	if err != nil {
		t.Fatal(err)
	}
	save := func(kind, id string, v any) {
		t.Helper()
		if err := store.Save(kind, id, "", v); err != nil {
			t.Fatal(err)
		}
	}
	save("repository_binding", "single", map[string]any{"keyId": key.ID, "projectId": "old", "fullName": "pending"})
	save("repository_binding", "unattached", map[string]any{"keyId": key.ID, "fullName": "stale"})
	save("source", "source", domain.Source{KeyID: key.ID, ProjectID: "old", BindingID: "single", RepositoryName: "resolved"})
	save("source", "copy", domain.Source{KeyID: key.ID, ProjectID: "another", BindingID: "single", Name: "second"})
	save("pool", "lab", domain.Pool{Name: "Lab", KeyID: key.ID, Machines: []domain.Machine{{ID: "inherited", KeyID: key.ID}, {ID: "split", KeyID: 303, Name: "Split"}}})
	uses, err := store.SSHKeyUsages()
	if err != nil {
		t.Fatal(err)
	}
	if got := uses[303]; len(got) != 1 || got[0].ID != "lab/split" || got[0].Name != "Lab / Split" {
		t.Fatal(got)
	}
	want := []SSHKeyUsage{
		{Kind: "pool", ID: "lab", Name: "Lab"},
		{Kind: "repository", ID: "single", ProjectID: "another", Name: "second"},
		{Kind: "repository", ID: "single", ProjectID: "old", Name: "resolved"},
		{Kind: "repository", ID: "unattached", Name: "stale"},
	}
	if !slices.Equal(uses[key.ID], want) {
		t.Fatalf("references: %+v", uses[key.ID])
	}
	keys, err := store.ListSSHKeysFor("owner")
	if err != nil || len(keys) != 1 || !slices.Equal(keys[0].Usages, want) {
		t.Fatal("inconsistent usage snapshot", err)
	}
	if global, err := store.ListSSHKeysFor(""); err != nil || len(global) > 0 {
		t.Fatal("personal key exposed", err)
	}
	if err := store.DropPrivSSHKey(key.ID); err == nil {
		t.Fatal("deleted referenced key")
	}
}

func TestAmbiguousHistoricalKeyIDsBlockDeletion(t *testing.T) {
	store := newKeyTestInstance(t)
	key, err := store.GenerateSSHKey()
	if err != nil {
		t.Fatal(err)
	}
	for _, data := range []string{
		`{"keyId":0,"KeyID":1}`, `{"keyId":0,"keyId":1}`, `{"keyId":"1"}`,
		`{"machines":[{"keyID":1}]}`, `{"machines":"not an array"}`,
	} {
		if _, err := store.db.Exec("INSERT OR REPLACE INTO targets(kind,id,data) VALUES ('pool','old',?)", data); err != nil {
			t.Fatal(err)
		}
		if err := store.DropPrivSSHKey(key.ID); err == nil {
			t.Fatal("unreadable key reference allowed removal", data)
		}
		if _, err := store.PrivateKey(key.ID); err != nil {
			t.Fatal(err)
		}
	}
}
