package datastore

import (
	"reflect"
	"testing"
)

func TestResourceBatchBindsIDsAndProjectsFields(t *testing.T) {
	store, err := Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()

	for _, id := range []string{"one", "quote' OR TRUE --"} {
		if err := store.Save(
			"file_change",
			id,
			"agent",
			map[string]any{
				"id":    id,
				"path":  id + ".py",
				"patch": "private content",
			},
		); err != nil {
			t.Fatal(err)
		}
	}

	const key = "quote' OR TRUE --"
	for _, entry := range []struct{ kind, id, parent, embedded string }{
		{"tool_activity", key, "elsewhere", "elsewhere"},
		{"tool_activity", "missing", "agent", "elsewhere"},
		{"file_change", "foreign", "elsewhere", "elsewhere"},
		{"file_change", "mismatched", "agent", "elsewhere"},
	} {
		if err := store.Save(entry.kind, entry.id, entry.parent, map[string]any{
			"agentId": entry.embedded, "messageId": key, "activities": []map[string]any{{"name": "private"}}, "path": "private",
		}); err != nil {
			t.Fatal(err)
		}
	}
	rows := []map[string]any{{"id": key}, {"id": "missing"}}
	start := store.ReadQueryCount()
	err = store.AddMessageDetails("agent", rows, true, []string{"path"})
	if err != nil || store.ReadQueryCount()-start != 1 || !reflect.DeepEqual(rows[0]["changes"], []map[string]any{{"path": key + ".py"}}) || rows[1]["change"] != nil {
		t.Fatalf("bound lookup or field projection failed: %v %v", rows, err)
	}
	for _, row := range rows {
		if a, _ := row["activities"].([]map[string]any); len(a) != 0 {
			t.Fatal("cross-conversation activity", a)
		}
	}
	if err := store.AddMessageDetails("agent", make([]map[string]any, 501), true, nil); err == nil {
		t.Fatal("unbounded batch accepted")
	}
}
