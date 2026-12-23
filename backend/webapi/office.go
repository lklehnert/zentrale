package webapi

import (
	"compress/gzip"
	"mime"
	"net/url"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"strconv"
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
	plain, plainErr := os.Stat(filename)
	compressed, compressedErr := os.Stat(filename + ".gz")
	hasPlain := plainErr == nil && plain.Mode().IsRegular()
	hasGzip := compressedErr == nil && compressed.Mode().IsRegular()
	if !hasPlain && !hasGzip {
		return echo.ErrNotFound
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
	if hasGzip {
		headers.Add("Vary", "Accept-Encoding")
		if c.Request().Header.Get("Range") == "" && acceptsOfficeGzip(c.Request().Header.Get("Accept-Encoding")) {
			headers.Set("Content-Encoding", "gzip")
			headers.Set("Content-Type", mime.TypeByExtension(filepath.Ext(filename)))
			return c.File(filename + ".gz")
		}
		if !hasPlain {
			// Compact releases keep a single copy. Stream a full identity
			// response without buffering large WASM files or writing to disk.
			file, err := os.Open(filename + ".gz")
			if err != nil {
				return echo.ErrNotFound
			}
			defer file.Close()
			decoder, err := gzip.NewReader(file)
			if err != nil {
				return err
			}
			defer decoder.Close()
			return c.Stream(200, mime.TypeByExtension(filepath.Ext(filename)), decoder)
		}
	}
	return c.File(filename)
}

func acceptsOfficeGzip(header string) bool {
	for _, entry := range strings.Split(header, ",") {
		coding, options, _ := strings.Cut(entry, ";")
		if !strings.EqualFold(strings.TrimSpace(coding), "gzip") {
			continue
		}
		for _, option := range strings.Split(options, ";") {
			name, value, ok := strings.Cut(option, "=")
			if ok && strings.TrimSpace(name) == "q" {
				quality, err := strconv.ParseFloat(strings.TrimSpace(value), 64)
				return err == nil && quality > 0 && quality <= 1
			}
		}
		return true
	}
	return false
}
