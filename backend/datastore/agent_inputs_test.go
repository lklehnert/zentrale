package datastore

import (
	"database/sql"
	"errors"
	"fmt"
	"path/filepath"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func TestNativeInboxCommit(t *testing.T) {
	path := filepath.Join(t.TempDir(), "inbox.db")
	const peers = 6
	var stores [peers]*Instance
	for i := range stores {
		store, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer store.Close()
		stores[i] = store
	}
	db := stores[0]
	if _, err := db.db.Exec("INSERT INTO users(id,username,name,role,password_hash) VALUES ('owner','owner','Owner','user','test'),('other','other','Other','user','test')"); err != nil {
		t.Fatal(err)
	}
	chat := domain.Agent{ID: "chat", ChatOwnerID: "owner", Role: "main"}
	if err := db.Save("agent", chat.ID, "", chat); err != nil {
		t.Fatal(err)
	}
	send := domain.AgentInput{ID: "original", AgentID: chat.ID, Text: "same text", Mode: "queue", CreatedAt: time.Now().UTC()}
	if _, _, err := db.Enqueue("other", send, true); err == nil {
		t.Fatal("unrelated actor admitted")
	}
	if _, _, err := db.Enqueue("owner", send, false); err == nil {
		t.Fatal("new work admitted while stopped")
	}
	if _, err := db.db.Exec("CREATE TRIGGER fail_stop BEFORE INSERT ON work_queue WHEN NEW.kind='agent_stop' BEGIN SELECT RAISE(ABORT,'test rollback'); END"); err != nil {
		t.Fatal(err)
	}
	if _, _, err := db.Enqueue("owner", send, true); err == nil {
		t.Fatal("missing failure")
	}
	if err := db.Load("agent_input", send.ID, new(domain.AgentInput)); !errors.Is(err, sql.ErrNoRows) {
		t.Fatal("partial receipt", err)
	}
	if _, err := db.db.Exec("DROP TRIGGER fail_stop"); err != nil {
		t.Fatal(err)
	}

	type response struct {
		input domain.AgentInput
		fresh bool
		err   error
	}
	run := func(same bool) int {
		start := make(chan struct{})
		out := make(chan response, peers)
		for index, store := range stores {
			go func() {
				input := send
				if !same {
					input.ID = fmt.Sprintf("next-%d", index)
				}
				<-start
				saved, fresh, err := store.Enqueue("owner", input, true)
				out <- response{saved, fresh, err}
			}()
		}
		close(start)
		count := 0
		for range peers {
			r := <-out
			if r.err != nil {
				if same || r.err.Error() != "message queue is full (100 pending messages)" {
					t.Fatal(r.err)
				}
				continue
			}
			if r.input.Status != "queued" || r.input.Text != send.Text {
				t.Fatal("lost message", r.input)
			}
			if r.fresh {
				count++
			}
		}
		return count
	}
	if fresh := run(true); fresh != 1 {
		t.Fatal("duplicate receipts", fresh)
	}
	for i := range 98 {
		input := send
		input.ID = fmt.Sprintf("fill-%d", i)
		if _, _, err := db.Enqueue("owner", input, true); err != nil {
			t.Fatal(i, err)
		}
	}
	if fresh := run(false); fresh != 1 {
		t.Fatal("capacity race", fresh)
	}
	if _, fresh, err := db.Enqueue("owner", send, false); err != nil || fresh {
		t.Fatal("replay during maintenance", fresh, err)
	}
	if _, err := db.db.Exec("UPDATE users SET disabled=1 WHERE id='owner'"); err != nil {
		t.Fatal(err)
	}
	if _, _, err := db.Enqueue("owner", send, true); err == nil {
		t.Fatal("replay after revocation")
	}
}

func TestInboxCannotReplaceHistory(t *testing.T) {
	db, err := Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	chat := domain.Agent{ID: "chat", ChatOwnerID: "owner", Role: "main"}
	if err := db.Save("agent", chat.ID, "", chat); err != nil {
		t.Fatal(err)
	}
	input := domain.AgentInput{ID: "occupied", AgentID: chat.ID, Text: "new", Mode: "steer", CreatedAt: time.Now().UTC()}
	message := domain.Message{ID: input.ID, AgentID: "other", Role: "assistant", Content: "original"}
	if err := db.Save("message", message.ID, message.AgentID, message); err != nil {
		t.Fatal(err)
	}
	if _, _, err := db.Enqueue("", input, true); err == nil {
		t.Fatal("existing transcript ID accepted")
	}
	input.ID = "late"
	if _, fresh, err := db.Enqueue("", input, true); err != nil || !fresh {
		t.Fatal(fresh, err)
	}
	message.ID = input.ID
	if err := db.Save("message", message.ID, message.AgentID, message); err != nil {
		t.Fatal(err)
	}
	input.Status = "active"
	if err := db.SaveResources([]ResourceWrite{
		{Kind: "agent_input", ID: input.ID, Parent: chat.ID, Value: input},
		{Kind: "message", ID: input.ID, Parent: chat.ID, Value: domain.Message{ID: input.ID, Role: "user", AgentID: chat.ID, Content: input.Text}},
	}); err == nil {
		t.Fatal("late transcript collision")
	}
	var saved domain.Message
	if err := db.Load("message", message.ID, &saved); err != nil || saved.Content != message.Content || saved.AgentID != message.AgentID {
		t.Fatal(saved, err)
	}
	if err := db.Load("agent_input", input.ID, &input); err != nil || input.Status != "pending" {
		t.Fatal("delivery did not roll back", input, err)
	}
}
