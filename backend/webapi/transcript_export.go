package webapi

import (
	"database/sql"
	"errors"
	"net/http"
	"slices"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

type exportedThread struct {
	ID       string           `json:"id"`
	ParentID string           `json:"parentId"`
	Name     string           `json:"name"`
	Role     string           `json:"role"`
	Messages []map[string]any `json:"messages"`
	Goal     *domain.Goal     `json:"goal,omitempty"`
}

type transcriptArchive struct {
	Version          int                          `json:"version"`
	ExportedAt       time.Time                    `json:"exportedAt"`
	ProjectID        string                       `json:"projectId"`
	ProjectName      string                       `json:"projectName"`
	ProjectDirectory string                       `json:"projectDirectory"`
	Threads          []exportedThread             `json:"threads"`
	Attachments      map[string]map[string][]byte `json:"attachments"`
}

func (server *Server) transcriptExport(w http.ResponseWriter, r *http.Request, agentID string) error {
	w.Header().Set("Cache-Control", "no-store")
	if !server.sameOrigin(r) {
		return reject(http.StatusForbidden)
	}
	user, ok := server.Auth.User(server.token(r))
	if !ok {
		return reject(http.StatusUnauthorized)
	}

	root, group, err := server.Store.ConversationHeader(user.ID, agentID, "")
	if err != nil {
		return reject(http.StatusNotFound)
	}
	ctx := r.Context()
	threads, err := server.Store.ExportThreads(ctx, user.ID, root)
	if err != nil {
		return err
	}
	if len(threads) == 0 {
		return reject(http.StatusNotFound)
	}
	archive := transcriptArchive{
		Version: 1, ExportedAt: time.Now().UTC(), ProjectID: root.ProjectID,
		ProjectName: group.WorkspaceName, ProjectDirectory: group.Directory,
		Attachments: make(map[string]map[string][]byte),
	}
	for _, record := range threads {
		thread := exportedThread{ID: record.ID, ParentID: record.ParentID, Role: record.Role, Name: record.Name}
		messages, err := server.Store.MessageHistory(ctx, thread.ID)
		if err != nil {
			return err
		}
		thread.Messages = make([]map[string]any, 0, len(messages))
		for _, message := range messages {
			thread.Messages = append(thread.Messages, mapOf(message))
			for _, attachment := range message.Attachments {
				if err := server.archiveAttachment(&archive, thread.ID, attachment.ID); err != nil {
					return err
				}
			}
		}
		for batch := range slices.Chunk(thread.Messages, 100) {
			if err := server.Store.AddMessageDetails(thread.ID, batch, true, []string{"id", "messageId", "path", "kind", "patch", "added", "removed", "truncated", "notice"}); err != nil {
				return err
			}
		}
		if thread.Role != "approver" {
			thread.Goal, err = server.Engine.CurrentGoal(thread.ID)
			if err != nil {
				return err
			}
		}

		archive.Threads = append(archive.Threads, thread)
	}
	return writeJSON(w, http.StatusOK, archive)
}

func (server *Server) archiveAttachment(archive *transcriptArchive, agentID, id string) error {
	files := archive.Attachments[agentID]
	if _, ok := files[id]; ok {
		return nil
	}
	_, data, err := server.Store.Attachment(agentID, id)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return err
	}
	if files == nil {
		files = make(map[string][]byte)
		archive.Attachments[agentID] = files
	}
	// Older messages may reference an attachment that only lived on a VM.
	// Keep its metadata, but don't start a VM or read arbitrary workspace files.
	files[id] = data
	return nil
}
