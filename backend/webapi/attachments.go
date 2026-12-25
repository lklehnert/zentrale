package webapi

import (
	"context"
	"errors"
	"mime"
	"net/http"
	"time"

	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/agent"
)

func inputAttachmentArgs() graphql.FieldConfigArgument {
	args := graphql.FieldConfigArgument{}
	for _, name := range []string{"agentId", "id", "text", "mode"} {
		args[name] = &graphql.ArgumentConfig{Type: graphql.NewNonNull(graphql.String)}
	}
	args["attachmentIds"] = &graphql.ArgumentConfig{Type: graphql.NewList(graphql.NewNonNull(graphql.String))}
	return args
}

func (server *Server) attachment(w http.ResponseWriter, r *http.Request, agentID, id string) error {
	w.Header().Set("Cache-Control", "private, no-store")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	if !server.sameOrigin(r) || r.Header.Get("Sec-Fetch-Site") == "cross-site" {
		return reject(http.StatusForbidden, "origin rejected")
	}
	user, ok := server.Auth.User(server.token(r))
	if !ok {
		return reject(http.StatusUnauthorized, "authentication required")
	}
	if expected := r.Header.Get("X-Zentrale-Account"); expected != "" && expected != user.ID {
		return reject(http.StatusConflict, "account changed")
	}
	if server.agentAccess(user, agentID, r.Method == http.MethodPost) != nil {
		return reject(http.StatusNotFound)
	}
	owner, err := server.Engine.UserAttachmentTarget(agentID)
	if err != nil {
		return reject(http.StatusForbidden, "attachment target rejected")
	}

	action := agent.AttachmentRequest(id, r.Method == http.MethodPost, r.URL.Query().Get("download") == "1", owner.ChatOwnerID != "", r.ContentLength)
	switch action {
	case agent.InvalidAttachment:
		return reject(http.StatusBadRequest, "invalid attachment ID")
	case agent.AttachmentTooLarge:
		return reject(http.StatusRequestEntityTooLarge, "attachment exceeds 25 MiB")
	case agent.Upload:
		return server.uploadAttachment(w, r, agentID, id)
	case agent.Download, agent.Preview:
		metadata, data, err := server.Engine.ReadAttachment(owner, id, action == agent.Preview)
		if err != nil {
			return reject(http.StatusNotFound, "attachment not found")
		}
		if action == agent.Preview {
			return writeBody(w, http.StatusOK, metadata.MimeType, data)
		}
		disposition := mime.FormatMediaType("attachment", map[string]string{"filename": metadata.Name})
		if disposition == "" {
			disposition = "attachment"
		}
		headers := w.Header()
		headers.Set("Content-Disposition", disposition)
		headers.Set("Content-Security-Policy", "sandbox; default-src 'none'")
		return writeBody(w, http.StatusOK, "application/octet-stream", data)
	default:
		return reject(http.StatusNotFound, "attachment not found")
	}
}

func (server *Server) uploadAttachment(w http.ResponseWriter, r *http.Request, agentID, id string) error {
	ctx, cancel := context.WithTimeout(r.Context(), 10*time.Minute)
	defer cancel()
	// Interrupt a stalled raw body read even if the client stops sending data.
	controller := http.NewResponseController(w)
	_ = controller.SetReadDeadline(time.Now().Add(10 * time.Minute))
	defer controller.SetReadDeadline(time.Time{})
	body := http.MaxBytesReader(w, r.Body, agent.MaxAttachmentBytes)
	defer body.Close()
	stopRead := context.AfterFunc(ctx, func() { _ = body.Close() })
	defer stopRead()
	metadata, err := server.Engine.UploadAttachment(ctx, agentID, id, r.URL.Query().Get("name"), r.Header.Get("Content-Type"), body)
	if err != nil {
		var maximum *http.MaxBytesError
		if errors.As(err, &maximum) {
			return reject(http.StatusRequestEntityTooLarge, "attachment exceeds 25 MiB")
		}
		return reject(http.StatusBadRequest, err.Error())
	}
	return writeJSON(w, http.StatusOK, metadata)
}
