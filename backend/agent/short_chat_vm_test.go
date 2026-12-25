package agent

import (
	"testing"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

func addTestChatUser(t *testing.T, engine *Engine, name string) string {
	t.Helper()
	user := domain.User{ID: NewID(), Username: name, Name: name, Role: domain.RoleUser}
	if err := engine.Store.InsertAccount(datastore.Account{User: user, PasswordHash: "test-only-hash"}); err != nil {
		t.Fatal(err)
	}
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
