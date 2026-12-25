package webapi

import (
	"net/http"
	"time"
)

const OIDCCallbackPath = "/auth/oidc/callback"

func (server *Server) setSessionCookie(w http.ResponseWriter, r *http.Request, token string) {
	sameSite := http.SameSiteStrictMode
	if server.OIDC != nil {
		sameSite = http.SameSiteLaxMode
	}

	maxAge := -1
	if token != "" {
		maxAge = int(server.Auth.SessionLifetime() / time.Second)
	}

	http.SetCookie(w, &http.Cookie{
		Name:     "zentrale_session",
		Value:    token,
		Path:     "/",
		HttpOnly: true,
		Secure:   server.SecureCookie || r.TLS != nil,
		SameSite: sameSite,
		MaxAge:   maxAge,
	})
}

func (server *Server) startOIDC(w http.ResponseWriter, r *http.Request) error {
	if err := server.OIDC.Start(w, r); err != nil {
		return writeBody(w, http.StatusServiceUnavailable, "text/plain; charset=UTF-8", []byte("OpenID Connect login is temporarily unavailable."))
	}
	return nil
}

func (server *Server) signIn(w http.ResponseWriter, r *http.Request) error {
	w.Header().Set("Cache-Control", "no-store")
	if server.Auth.Valid(server.token(r)) {
		return redirect(w, http.StatusSeeOther, "/")
	}
	return server.startOIDC(w, r)
}

func (server *Server) callback(w http.ResponseWriter, r *http.Request) error {
	identity, err := server.OIDC.Callback(w, r)
	if err != nil {
		return writeBody(w, http.StatusUnauthorized, "text/plain; charset=UTF-8", []byte("OpenID Connect login failed. Open Zentrale to try again."))
	}

	token, err := server.Auth.LoginOIDC(identity.Issuer, identity.Subject, identity.PreferredUsername, identity.Name)
	if err != nil {
		return writeBody(w, http.StatusForbidden, "text/plain; charset=UTF-8", []byte("This OpenID Connect identity could not sign in to Zentrale. Contact your administrator."))
	}

	server.setSessionCookie(w, r, token)
	return redirect(w, http.StatusSeeOther, identity.ReturnPath)
}
