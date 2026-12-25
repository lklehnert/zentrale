package agent

import (
	"testing"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

func insertTestUser(t *testing.T, store *datastore.Instance, user domain.User) {
	t.Helper()
	if _, err := store.BootstrapAccount(datastore.Account{User: domain.User{ID: domain.InitialUserID, Username: "fixture-admin", Role: domain.RoleAdmin}, PasswordHash: "fixture"}, ""); err != nil {
		t.Fatal(err)
	}
	if err := store.SaveAccount(domain.InitialUserID, datastore.Account{User: user, PasswordHash: "test-only-hash"}, true); err != nil {
		t.Fatal(err)
	}
}

func addTestChatUser(t *testing.T, engine *Engine, name string) string {
	t.Helper()
	user := domain.User{ID: NewID(), Username: name, Name: name, Role: domain.RoleUser}
	insertTestUser(t, engine.Store, user)
	return user.ID
}

func createTestShortChat(t *testing.T, engine *Engine, ownerID string) domain.Agent {
	t.Helper()
	chat, err := engine.CreateConversation(ownerID, ConversationOptions{Name: "Test short chat"})
	if err != nil {
		t.Fatal(err)
	}
	return chat
}
