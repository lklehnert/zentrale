package webapi

import (
	"encoding/json"
	"net/http"

	"github.com/lklehnert/zentrale/agent"
)

func (server *Server) agentSSHAccess(w http.ResponseWriter, r *http.Request, id string) error {
	w.Header().Set("Cache-Control", "private, no-store")
	if !server.sameOrigin(r) || r.Header.Get("Sec-Fetch-Site") == "cross-site" {
		return reject(http.StatusForbidden)
	}
	user, ok := server.Auth.User(server.token(r))
	if !ok {
		return reject(http.StatusUnauthorized)
	}

	record, grant, err := server.Store.ConversationHeader(user.ID, id, "")
	if err != nil {
		return reject(http.StatusNotFound)
	}
	canEdit := grant.Permission == "owner" && !grant.Archived && (record.ProjectID == "" || !server.Engine.ProjectOperation(record.ProjectID).Active)
	var compatible bool
	if r.Method == http.MethodPost {
		if !canEdit {
			return reject(http.StatusForbidden)
		}
		var request struct {
			Action string `json:"action"`
		}
		body := http.MaxBytesReader(w, r.Body, 16<<10)
		if err := json.NewDecoder(body).Decode(&request); err != nil || request.Action != "compatible" {
			return reject(http.StatusBadRequest)
		}
		compatible = true
	}
	access, err := server.Engine.AgentSSHAccess(id, compatible)
	if err != nil {
		return reject(http.StatusInternalServerError, "agent SSH access unavailable")
	}
	return writeJSON(w, http.StatusOK, struct {
		agent.AgentSSHAccess
		CanEdit bool `json:"canEdit"`
	}{access, canEdit})
}
