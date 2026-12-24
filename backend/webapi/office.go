package webapi

import (
	"net/url"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"strings"

	"github.com/labstack/echo/v4"
)

var officeBundleVersion = regexp.MustCompile(`^[0-9a-f]{20}$`)

// Office is a static browser bundle. This route never takes documents, reads
// application data, or forwards requests to an Office service.
func (server *Server) officeAsset(c echo.Context) error {
	// The editor emits repeated slashes in some of its bundled font paths.
	asset := path.Clean(c.Param("*"))
	if asset == "." || !filepath.IsLocal(asset) {
		return echo.ErrNotFound
	}
	filename := filepath.Join(server.Frontend, "office", filepath.FromSlash(asset))
	version, _, _ := strings.Cut(asset, "/")
	versioned := officeBundleVersion.MatchString(version)
	// Older open tabs still request the unversioned paths. Serve the current
	// bundle there without assigning a long lifetime to those URLs.
	if asset != "VERSION" && !versioned {
		if current, err := os.ReadFile(filepath.Join(server.Frontend, "office", "VERSION")); err == nil && officeBundleVersion.Match(current) {
			filename = filepath.Join(server.Frontend, "office", string(current), filepath.FromSlash(asset))
		}
	}
	host := c.Request().Host
	if server.Origin != "" {
		if origin, err := url.Parse(server.Origin); err == nil && origin.Host != "" {
			host = origin.Host
		}
	}
	if host == "" || strings.ContainsAny(host, " \t\r\n'\"*/;,@?#\\") {
		return echo.ErrBadRequest
	}
	// Permit only these static assets, including when the editor's origin is
	// opaque or TLS terminates at a reverse proxy. No authenticated API paths.
	assets := "http://" + host + "/office/ https://" + host + "/office/"
	scriptPolicy := " 'wasm-unsafe-eval'"
	framePolicy := ""
	if strings.HasSuffix(asset, ".html") {
		// The pinned editor compiles its own UI templates inside the sandbox.
		// Neither the main application nor the converter worker needs eval.
		scriptPolicy = " 'unsafe-inline' 'unsafe-eval'"
		framePolicy = "; sandbox allow-scripts"
	}
	policy := "default-src 'none'; script-src " + assets + scriptPolicy + "; " +
		"connect-src " + assets + " blob: data:; img-src " + assets + " blob: data:; " +
		"style-src " + assets + " 'unsafe-inline'; font-src " + assets + " data:; " +
		"worker-src blob:; frame-ancestors 'self'; base-uri 'none'; form-action 'none'" + framePolicy

	headers := c.Response().Header()
	if versioned {
		headers.Set("Cache-Control", "public, max-age=31536000, immutable")
	} else {
		headers.Set("Cache-Control", "no-cache")
	}
	headers.Set("Content-Security-Policy", policy)
	headers.Set("Access-Control-Allow-Origin", "*")
	headers.Set("Referrer-Policy", "no-referrer")
	return serveBundleAsset(c, filename)
}
