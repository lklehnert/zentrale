package webapi

import (
	"net/http"
	"strconv"

	"github.com/labstack/echo/v4"
	"github.com/lklehnert/zentrale/domain"
)

func (server *Server) sideThreadUser(request echo.Context) (domain.User, error) {
	user, ok := server.Auth.User(server.token(request.Request()))
	if !ok {
		return user, echo.ErrUnauthorized
	}
	if !server.sameOrigin(request.Request()) {
		return user, echo.ErrForbidden
	}
	if err := server.projectAgentAccess(user, request.Param("agent"), false); err != nil {
		return user, echo.ErrNotFound
	}
	return user, nil
}

func sideThreadPage(request echo.Context, maximum int) (limit, offset int, err error) {
	limit = 20
	if value := request.QueryParam("limit"); value != "" {
		limit, err = strconv.Atoi(value)
		if err != nil || limit < 1 || limit > maximum {
			return 0, 0, echo.ErrBadRequest
		}
	}
	if value := request.QueryParam("offset"); value != "" {
		offset, err = strconv.Atoi(value)
		if err != nil || offset < 0 || offset > 1_000_000 {
			return 0, 0, echo.ErrBadRequest
		}
	}
	return limit, offset, nil
}

func (server *Server) listSideThreads(request echo.Context) error {
	user, err := server.sideThreadUser(request)
	if err != nil {
		return err
	}
	limit, offset, err := sideThreadPage(request, 50)
	if err != nil {
		return err
	}
	threads, err := server.Engine.ListSideThreads(user.ID, request.Param("agent"), limit, offset)
	if err != nil {
		return echo.ErrNotFound
	}
	return request.JSON(http.StatusOK, threads)
}

func (server *Server) sideThreadExchanges(request echo.Context) error {
	user, err := server.sideThreadUser(request)
	if err != nil {
		return err
	}
	limit, offset, err := sideThreadPage(request, 64)
	if err != nil {
		return err
	}
	exchanges, err := server.Engine.SideThreadExchanges(user.ID, request.Param("agent"), request.Param("thread"), limit, offset)
	if err != nil {
		return echo.ErrNotFound
	}
	return request.JSON(http.StatusOK, exchanges)
}

func (server *Server) deleteSideThread(request echo.Context) error {
	user, err := server.sideThreadUser(request)
	if err != nil {
		return err
	}
	if err := server.Engine.DeleteSideThread(user.ID, request.Param("agent"), request.Param("thread")); err != nil {
		return echo.NewHTTPError(http.StatusConflict, err.Error())
	}
	return request.NoContent(http.StatusNoContent)
}
