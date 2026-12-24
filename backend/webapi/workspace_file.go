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

	"github.com/labstack/echo/v4"
	"github.com/lklehnert/zentrale/agent"
)

func (server *Server) workspaceChanges(c echo.Context) error {
	r := c.Request()
	user, ok := server.Auth.User(server.token(r))
	if !ok {
		return echo.ErrUnauthorized
	}
	group, access, err := server.Store.AgentAccess(user.ID, c.Param("agent"), true)
	if err != nil || server.checkAccess(access, group, r.Method == http.MethodPost) != nil {
		return echo.ErrNotFound
	}
	c.Response().Header().Set("Cache-Control", "private, no-store")
	if !server.sameOrigin(r) || r.Header.Get("Sec-Fetch-Site") == "cross-site" {
		return echo.ErrForbidden
	}
	request := agent.WorkspaceGitRequest{Path: c.QueryParam("path"), Selected: c.QueryParam("selected")}
	if r.Method == http.MethodPost {
		body := http.MaxBytesReader(c.Response().Writer, r.Body, 16<<10)
		if err := json.NewDecoder(body).Decode(&request); err != nil || request.Action == "" {
			return echo.ErrBadRequest
		}
	}
	changes, err := server.Engine.WorkspaceChanges(r.Context(), c.Param("agent"), request)
	if err != nil {
		return echo.NewHTTPError(http.StatusBadGateway, err.Error())
	}
	if changes.Error != "" {
		return echo.NewHTTPError(http.StatusConflict, changes.Error)
	}
	return c.JSON(http.StatusOK, changes)
}

func (server *Server) workspaceFile(c echo.Context) error {
	r := c.Request()
	response := c.Response()
	response.Header().Set("Cache-Control", "private, no-store")
	if !server.sameOrigin(r) || r.Header.Get("Sec-Fetch-Site") == "cross-site" {
		return echo.ErrForbidden
	}
	if !server.Auth.Valid(server.token(r)) {
		return echo.ErrUnauthorized
	}
	query := r.URL.Query()
	preview := query.Get("preview")
	// Leave room for the size header in the daemon's 64 MiB output budget.
	limit := int64((64 << 20) - 4096)
	switch preview {
	case "text":
		limit = 2 << 20
	case "gaeb":
		limit = 20 << 20
	case "pdf":
		limit = 32 << 20
	case "office", "image":
		limit = 25 << 20
	}
	err := server.Engine.ReadWorkspaceFile(r.Context(), c.Param("project"), query.Get("agent"), query.Get("path"), limit, func(name string, size int64, source io.Reader) error {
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
		response.WriteHeader(http.StatusOK)
		_, err := io.CopyN(response, source, size)
		return err
	})
	switch {
	case err == nil || r.Context().Err() != nil:
		return nil
	case errors.Is(err, agent.ErrWorkspaceFileNotFound):
		return echo.ErrNotFound
	case errors.Is(err, agent.ErrWorkspaceFileTooLarge):
		return echo.NewHTTPError(http.StatusRequestEntityTooLarge)
	default:
		slog.Warn("workspace file transfer failed", "project", c.Param("project"), "error", err)
		if response.Committed {
			return nil
		}
		return echo.NewHTTPError(http.StatusBadGateway, "workspace file unavailable")
	}
}
