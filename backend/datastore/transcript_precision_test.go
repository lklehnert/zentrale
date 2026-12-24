package datastore

import "testing"

func TestTranscriptOrdersNanosecondsAndTimezonesAcrossCursorPages(t *testing.T) {
	for _, stamps := range []struct {
		format string
		first  string
		last   string
	}{
		{"fixed UTC", "2026-01-01 00:00:00.123456100+00:00", "2026-01-01 00:00:00.123456300+00:00"},
		{"mixed zones", "2026-01-01 00:00:00.1234561Z", "2025-12-31T22:00:00.1234563-02:00"},
	} {
		t.Run(stamps.format, func(t *testing.T) {
			testTranscriptTimestampPrecision(t, stamps.first, stamps.last)
		})
	}
}

func testTranscriptTimestampPrecision(t *testing.T, oldInstant, newInstant string) {
	t.Helper()
	store, err := Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	for _, item := range []struct{ id, instant string }{
		{"oldest", "2026-01-01 00:00:00.000000000+00:00"}, {"z-old", oldInstant}, {"a-new", newInstant},
	} {
		if _, err := store.db.Exec(`INSERT INTO transcript(kind,id,parent_id,data,created_at) VALUES ('message',?,'agent',json_object('id',?),?)`, item.id, item.id, item.instant); err != nil {
			t.Fatal(err)
		}
	}
	if err := store.Save("goal_history", "goal", "agent", map[string]any{"id": "goal", "status": "complete", "updatedAt": "2026-01-01T02:00:00.123456200+02:00"}); err != nil {
		t.Fatal(err)
	}
	first, err := store.TranscriptBefore("agent", 2, "")
	if err != nil || len(first) != 2 || first[0]["id"] != "a-new" || first[1]["id"] != "goal:goal" {
		t.Fatal("timestamp precision lost", first, err)
	}
	beforeMessage, err := store.TranscriptBefore("agent", 2, "a-new")
	if err != nil || len(beforeMessage) != 2 || beforeMessage[0]["id"] != "goal:goal" || beforeMessage[1]["id"] != "z-old" {
		t.Fatal("message cursor lost or reordered an entry", beforeMessage, err)
	}
	second, err := store.TranscriptBefore("agent", 2, "goal:goal")
	if err != nil || len(second) != 2 || second[0]["id"] != "z-old" || second[1]["id"] != "oldest" {
		t.Fatal("cursor lost or reordered a message", second, err)
	}
}
