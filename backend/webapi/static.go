package webapi

import (
	"compress/gzip"
	"mime"
	"os"
	"path/filepath"
	"strconv"
	"strings"

	"github.com/labstack/echo/v4"
)

// Both web bundles can store just the compressed copy of a large asset.
// The caller selects the asset and sets its cache and security policies.
func serveBundleAsset(c echo.Context, filename string) error {
	plain, plainErr := os.Stat(filename)
	compressed, compressedErr := os.Stat(filename + ".gz")
	hasPlain := plainErr == nil && plain.Mode().IsRegular()
	hasGzip := compressedErr == nil && compressed.Mode().IsRegular()
	if !hasPlain && !hasGzip {
		return echo.ErrNotFound
	}

	headers := c.Response().Header()
	if hasGzip {
		headers.Add("Vary", "Accept-Encoding")
		if c.Request().Header.Get("Range") == "" && acceptsGzip(c.Request().Header.Get("Accept-Encoding")) {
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

func acceptsGzip(header string) bool {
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
