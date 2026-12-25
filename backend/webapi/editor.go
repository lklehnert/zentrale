package webapi

import (
	"encoding/json"
	"net/http"
	"net/http/httputil"
	"net/url"
	"strings"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
	"github.com/lklehnert/zentrale/vscode"
)

func (server *Server) ide(w http.ResponseWriter, request *http.Request, projectID, sessionID string) error {
	var project domain.Project
	if err := server.Store.Load("project", projectID, &project); err != nil {
		return reject(http.StatusNotFound)
	}

	session, err := server.Engine.Editors.Info(project, sessionID)
	launchURL := "/#/editor/" + url.PathEscape(project.ID)
	agentID := session.AgentID
	if agentID == "" {
		agentID = request.URL.Query().Get("agent")
	}

	if agentID != "" {
		launchURL += "?agent=" + url.QueryEscape(agentID)
	}

	if err != nil {
		if strings.Contains(request.Header.Get("Accept"), "text/html") {
			return redirect(w, http.StatusSeeOther, launchURL)
		}

		return reject(http.StatusConflict, err.Error())
	}

	prefix := "/ide/" + project.ID + "/" + session.ID
	if request.URL.Path == prefix+"/" &&
		request.Header.Get("Upgrade") == "" &&
		server.Engine.Editors.CurrentFor(project, session.AgentID).ID != session.ID {
		return redirect(w, http.StatusSeeOther, launchURL)
	}

	authority, machineName := session.MachineID, session.MachineName

	if session.Sandbox == remote.SandboxMicroVM {
		authority += ":" + project.ID + ":" + session.AgentID
		machineName += " · Fedora MicroVM"
	}

	if server.Workbench.Serve(w, request, prefix, session.Directory, authority, machineName) {
		return nil
	}

	endpoint := strings.TrimPrefix(request.URL.Path, prefix)
	endpoint = strings.TrimPrefix(endpoint, "/stable-"+vscode.CurrentRelease().Commit)
	websocket := strings.EqualFold(request.Header.Get("Upgrade"), "websocket")
	if !((websocket &&
		(endpoint == "" ||
			endpoint == "/")) ||
		endpoint == "/vscode-remote-resource" ||
		endpoint == "/delay-shutdown" ||
		endpoint == "/version") {
		return reject(http.StatusNotFound)
	}
	if websocket {
		releaseClient, err := server.Engine.Editors.Client(project.ID, session.ID)
		if err != nil {
			return reject(http.StatusConflict, err.Error())
		}
		defer releaseClient()
	}

	transport, release, err := server.Engine.Editors.Transport(project, session.ID)
	if err != nil {
		return reject(http.StatusConflict, err.Error())
	}
	defer release()
	defer transport.CloseIdleConnections()

	proxy := editorProxy(transport, prefix, server.SecureCookie || request.TLS != nil)
	proxy.ServeHTTP(w, request)

	return nil
}

func editorProxy(transport http.RoundTripper, prefix string, secure bool) *httputil.ReverseProxy {
	target := &url.URL{Scheme: "http", Host: "vscode"}
	proxy := httputil.NewSingleHostReverseProxy(target)
	original := proxy.Director
	proxy.Director = func(request *http.Request) {
		original(request)
		// The headless agent knows this base path. Only its workspace protocol and
		// remote resources arrive here; browser assets are served locally above.
		request.Header.Del("Authorization")
		cookies := request.Cookies()
		request.Header.Del("Cookie")

		for _, cookie := range cookies {
			if strings.HasPrefix(cookie.Name, "vscode-") {
				request.AddCookie(cookie)
			}
		}

		request.Header.Set("X-Forwarded-Host", request.Host)
		request.Header.Set("X-Forwarded-Prefix", prefix)

		if secure {
			request.Header.Set("X-Forwarded-Proto", "https")
		} else {
			request.Header.Set("X-Forwarded-Proto", "http")
		}
	}

	proxy.Transport = transport
	proxy.ModifyResponse = func(response *http.Response) error {
		cookies := response.Cookies()
		response.Header.Del("Set-Cookie")

		for _, cookie := range cookies {
			if !strings.HasPrefix(cookie.Name, "vscode-") {
				continue
			}

			cookie.Path, cookie.Domain, cookie.Secure = prefix+"/", "", secure
			response.Header.Add("Set-Cookie", cookie.String())
		}

		return nil
	}

	proxy.ErrorHandler = func(writer http.ResponseWriter, _ *http.Request, _ error) {
		writer.Header().Set("Content-Type", "application/json")
		writer.WriteHeader(http.StatusBadGateway)
		_ = json.NewEncoder(writer).Encode(map[string]string{
			"message": "remote editor disconnected; reconnect the editor",
		})
	}

	return proxy
}
