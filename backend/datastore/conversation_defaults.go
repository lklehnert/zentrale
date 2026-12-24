package datastore

import "errors"

type ShortChatSettings struct {
	RetentionDays  int    `json:"retentionDays"`
	VMLifetimeDays int    `json:"vmLifetimeDays"`
	VMTarget       string `json:"vmTarget,omitempty"`
}

func (i *Instance) ConversationSettings() (s ShortChatSettings, err error) {
	err = i.db.QueryRow("SELECT retention_days,lifetime_days,target FROM conversation_settings").Scan(&s.RetentionDays, &s.VMLifetimeDays, &s.VMTarget)
	return
}

func (i *Instance) SaveConversationSettings(s ShortChatSettings) error {
	result, err := i.db.Exec("UPDATE conversation_defaults SET retention=nullif(?,0),lifetime=nullif(?,0),target=? WHERE id=1", s.RetentionDays, s.VMLifetimeDays, s.VMTarget)
	if err != nil {
		return err
	}
	if n, err := result.RowsAffected(); err != nil || n != 1 {
		return errors.New("missing conversation defaults")
	}
	return nil
}
