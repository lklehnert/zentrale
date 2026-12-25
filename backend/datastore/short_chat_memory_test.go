package datastore

import (
	"path/filepath"
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

func TestShortChatMemorySurvivesReopening(t *testing.T) {
	path := filepath.Join(t.TempDir(), "zentrale.sqlite")
	store, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	const owner = "profile-owner"
	if ok, err := store.BootstrapAccount(Account{
		User: domain.User{ID: owner, Username: owner, Role: "user"}, PasswordHash: "test-hash",
	}, ""); err != nil || !ok {
		t.Fatal(err)
	}
	m, _, err := store.EditMemory(t.Context(), owner, "", "", MemoryEdit{Action: "save", Text: "Prefer short examples."})
	if err != nil || !m.Enabled || m.Revision != 1 {
		t.Fatal(m, err)
	}
	if _, _, err := store.EditMemory(t.Context(), owner, "", "", MemoryEdit{Action: "disable", Revision: 1}); err != nil {
		t.Fatal(err)
	}
	if err := store.Close(); err != nil {
		t.Fatal(err)
	}
	reopened, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer reopened.Close()
	if memory, err := reopened.ShortChatMemory(t.Context(), owner); err != nil || memory.Enabled || memory.Revision != 2 ||
		len(memory.Entries) != 1 || memory.Entries[0].Text != "Prefer short examples." {
		t.Fatalf("lost remembered preference or opt-out after reopening: %+v, %v", memory, err)
	}
}
