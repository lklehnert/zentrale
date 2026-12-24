package webapi

import (
	"encoding/json"
	"net/http"

	"github.com/labstack/echo/v4"
	"github.com/lklehnert/zentrale/agent"
)

func (server *Server) agentSSHAccess(c echo.Context) error {
	r := c.Request()
	c.Response().Header().Set("Cache-Control", "private, no-store")
	if !server.sameOrigin(r) || r.Header.Get("Sec-Fetch-Site") == "cross-site" {
		return echo.ErrForbidden
	}
	user, ok := server.Auth.User(server.token(r))
	if !ok {
		return echo.ErrUnauthorized
	}
	id := c.Param("agent")
	record, grant, err := server.Store.ConversationHeader(user.ID, id, "")
	if err != nil {
		return echo.ErrNotFound
	}
	canEdit := grant.Permission == "owner" && !grant.Archived && (record.ProjectID == "" || !server.Engine.ProjectOperation(record.ProjectID).Active)
	var compatible bool
	if r.Method == http.MethodPost {
		if !canEdit {
			return echo.ErrForbidden
		}
		var request struct {
			Action string `json:"action"`
		}
		body := http.MaxBytesReader(c.Response().Writer, r.Body, 16<<10)
		if err := json.NewDecoder(body).Decode(&request); err != nil || request.Action != "compatible" {
			return echo.ErrBadRequest
		}
		compatible = true
	}
	access, err := server.Engine.AgentSSHAccess(id, compatible)
	if err != nil {
		return echo.NewHTTPError(http.StatusInternalServerError, "agent SSH access unavailable").SetInternal(err)
	}
	return c.JSON(http.StatusOK, struct {
		agent.AgentSSHAccess
		CanEdit bool `json:"canEdit"`
	}{access, canEdit})
}
