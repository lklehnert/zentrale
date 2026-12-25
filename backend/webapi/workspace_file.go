package webapi

import (
	"encoding/json"
	"errors"
	"io"
	"log/slog"
	"mime"
	"net/http"
	"path"
	"strconv"
	"strings"

	"github.com/lklehnert/zentrale/agent"
)

func (server *Server) workspaceChanges(w http.ResponseWriter, r *http.Request, agentID string) error {
	user, ok := server.Auth.User(server.token(r))
	if !ok {
		return reject(http.StatusUnauthorized)
	}
	group, access, err := server.Store.AgentAccess(user.ID, agentID, true)
	if err != nil || server.checkAccess(access, group, r.Method == http.MethodPost) != nil {
		return reject(http.StatusNotFound)
	}
	w.Header().Set("Cache-Control", "private, no-store")
	if !server.sameOrigin(r) || r.Header.Get("Sec-Fetch-Site") == "cross-site" {
		return reject(http.StatusForbidden)
	}
	request := agent.WorkspaceGitRequest{Path: r.URL.Query().Get("path"), Selected: r.URL.Query().Get("selected")}
	if r.Method == http.MethodPost {
		body := http.MaxBytesReader(w, r.Body, 16<<10)
		if err := json.NewDecoder(body).Decode(&request); err != nil || request.Action == "" {
			return reject(http.StatusBadRequest)
		}
	}
	changes, err := server.Engine.WorkspaceChanges(r.Context(), agentID, request)
	if err != nil {
		return reject(http.StatusBadGateway, err.Error())
	}
	if changes.Error != "" {
		return reject(http.StatusConflict, changes.Error)
	}
	return writeJSON(w, http.StatusOK, changes)
}

func (server *Server) workspaceFile(response http.ResponseWriter, r *http.Request, projectID, agentID string) error {
	response.Header().Set("Cache-Control", "private, no-store")
	if !server.sameOrigin(r) || r.Header.Get("Sec-Fetch-Site") == "cross-site" {
		return reject(http.StatusForbidden)
	}
	token := server.token(r)
	user, ok := server.Auth.User(token)
	if !ok {
		return reject(http.StatusUnauthorized)
	}
	target, check, err := server.workspaceAccess(token, user.ID, projectID, agentID)
	if err != nil {
		return err
	}
	query := r.URL.Query()
	if projectID == "" && query.Has("agent") {
		return reject(http.StatusBadRequest)
	}
	preview, filename := query.Get("preview"), query.Get("path")
	limit := agent.WorkspaceFileLimit(preview)
	committed := false
	send := func(name string, size int64, source io.Reader) error {
		if err := check(); err != nil {
			return err
		}
		headers := response.Header()
		contentType := "application/octet-stream"
		if preview == "image" {
			// Embedded SVGs are images. Any direct navigation remains sandboxed.
			if detected := mime.TypeByExtension(path.Ext(name)); strings.HasPrefix(detected, "image/") {
				contentType = detected
			}
			headers.Set("Content-Security-Policy", "sandbox; default-src 'none'")
		}
		headers.Set("Content-Disposition", mime.FormatMediaType("attachment", map[string]string{"filename": name}))
		headers.Set("Content-Type", contentType)
		headers.Set("Content-Length", strconv.FormatInt(size, 10))
		committed = true
		response.WriteHeader(http.StatusOK)
		_, err := io.CopyN(response, source, size)
		return err
	}
	return server.whileAuthorized(r, check, func(r *http.Request) error {
		var err error
		if projectID == "" {
			err = server.Engine.ReadChatFile(r.Context(), target, filename, limit, send)
		} else {
			err = server.Engine.ReadWorkspaceFile(r.Context(), projectID, agentID, filename, limit, send)
		}
		var failure httpFailure
		switch {
		case err == nil, committed && r.Context().Err() != nil:
			return nil
		case errors.As(err, &failure):
			return failure
		case r.Context().Err() != nil, errors.Is(err, agent.ErrWorkspaceFileNotFound):
			return reject(http.StatusNotFound)
		case errors.Is(err, agent.ErrWorkspaceFileTooLarge):
			return reject(http.StatusRequestEntityTooLarge)
		default:
			slog.Warn("workspace file transfer failed", "project", projectID, "error", err)
			if committed {
				return nil
			}
			return reject(http.StatusBadGateway, "workspace file unavailable")
		}
	})
}
